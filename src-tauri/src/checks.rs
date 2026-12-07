use crate::config::{CheckConfig, CheckKind, Config, GitlabDefaults, GitlabPipelineCheck, HttpCheck, TcpCheck};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const USER_AGENT: &str = concat!("server-check/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Up,
    Down,
    Warn,
    Pending,
    Unknown,
}

impl Status {
    pub fn emoji(self) -> &'static str {
        match self {
            Status::Up => "🟢",
            Status::Down => "🔴",
            Status::Warn => "🟡",
            Status::Pending => "🔵",
            Status::Unknown => "⚪",
        }
    }

    /// Statuses that count as a real state change for notifications.
    pub fn is_settled(self) -> bool {
        matches!(self, Status::Up | Status::Down | Status::Warn)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    pub status: Status,
    pub message: String,
    pub latency_ms: Option<u64>,
    pub link: Option<String>,
    /// Unix epoch milliseconds.
    pub checked_at: i64,
}

struct Outcome {
    status: Status,
    message: String,
    link: Option<String>,
}

impl Outcome {
    fn new(status: Status, message: impl Into<String>) -> Self {
        Self { status, message: message.into(), link: None }
    }

    fn down(message: impl Into<String>) -> Self {
        Self::new(Status::Down, message)
    }

    fn with_link(mut self, link: impl Into<String>) -> Self {
        self.link = Some(link.into());
        self
    }
}

pub async fn run(check: &CheckConfig, cfg: &Config) -> CheckResult {
    let timeout = Duration::from_secs(check.timeout_secs.unwrap_or(cfg.timeout_secs).max(1));
    let start = Instant::now();
    let work = async {
        match &check.kind {
            CheckKind::Http(c) => http(c, timeout).await,
            CheckKind::Tcp(c) => tcp(c).await,
            CheckKind::GitlabPipeline(c) => gitlab(c, &cfg.gitlab, timeout).await,
        }
    };
    let outcome = tokio::time::timeout(timeout, work)
        .await
        .unwrap_or_else(|_| Outcome::down(format!("timed out after {}s", timeout.as_secs())));
    let latency = start.elapsed().as_millis() as u64;

    CheckResult {
        latency_ms: (outcome.status == Status::Up).then_some(latency),
        status: outcome.status,
        message: outcome.message,
        link: outcome.link,
        checked_at: now_ms(),
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

fn client(timeout: Duration, insecure: bool, follow_redirects: bool) -> reqwest::Result<reqwest::Client> {
    let redirect = if follow_redirects {
        reqwest::redirect::Policy::limited(10)
    } else {
        reqwest::redirect::Policy::none()
    };
    reqwest::Client::builder()
        .timeout(timeout)
        .danger_accept_invalid_certs(insecure)
        .redirect(redirect)
        .user_agent(USER_AGENT)
        .build()
}

/// reqwest's top-level messages are vague ("error sending request"); include the causes.
pub(crate) fn describe(e: reqwest::Error) -> String {
    if e.is_timeout() {
        return "timed out".into();
    }
    let e = e.without_url();
    let mut msg = e.to_string();
    let mut source = std::error::Error::source(&e);
    while let Some(s) = source {
        let s_msg = s.to_string();
        if !msg.contains(&s_msg) {
            msg.push_str(": ");
            msg.push_str(&s_msg);
        }
        source = s.source();
    }
    msg
}

async fn http(c: &HttpCheck, timeout: Duration) -> Outcome {
    let client = match client(timeout, c.insecure, c.follow_redirects) {
        Ok(client) => client,
        Err(e) => return Outcome::down(describe(e)),
    };
    let Ok(method) = reqwest::Method::from_bytes(c.method.to_ascii_uppercase().as_bytes()) else {
        return Outcome::down(format!("invalid method: {}", c.method));
    };
    let mut req = client.request(method, &c.url);
    for (k, v) in &c.headers {
        req = req.header(k, v);
    }
    if let Some(body) = &c.body {
        req = req.body(body.clone());
    }

    let resp = match req.send().await {
        Ok(resp) => resp,
        Err(e) => return Outcome::down(describe(e)).with_link(&c.url),
    };
    let code = resp.status();
    let status_ok = if c.expected_status.is_empty() {
        code.is_success() || code.is_redirection()
    } else {
        c.expected_status.contains(&code.as_u16())
    };
    if !status_ok {
        return Outcome::down(format!("HTTP {code}")).with_link(&c.url);
    }
    if let Some(needle) = &c.contains {
        match resp.text().await {
            Ok(body) if body.contains(needle.as_str()) => {}
            Ok(_) => {
                return Outcome::down(format!("HTTP {} · body missing \"{needle}\"", code.as_u16()))
                    .with_link(&c.url)
            }
            Err(e) => return Outcome::down(describe(e)).with_link(&c.url),
        }
    }
    Outcome::new(Status::Up, format!("HTTP {code}")).with_link(&c.url)
}

async fn tcp(c: &TcpCheck) -> Outcome {
    match tokio::net::TcpStream::connect((c.host.as_str(), c.port)).await {
        Ok(_) => Outcome::new(Status::Up, "port open"),
        Err(e) => Outcome::down(e.to_string()),
    }
}

#[derive(Deserialize)]
struct Pipeline {
    id: u64,
    status: String,
    #[serde(rename = "ref")]
    git_ref: Option<String>,
    web_url: Option<String>,
}

fn pipeline_status(s: &str) -> Status {
    match s {
        "success" => Status::Up,
        "failed" => Status::Down,
        "canceled" | "canceling" | "skipped" => Status::Warn,
        "created" | "waiting_for_resource" | "preparing" | "pending" | "running" | "manual"
        | "scheduled" => Status::Pending,
        _ => Status::Unknown,
    }
}

async fn gitlab(c: &GitlabPipelineCheck, defaults: &GitlabDefaults, timeout: Duration) -> Outcome {
    let base = c.base_url(defaults);
    let pipelines_page = format!("{base}/{}/-/pipelines", c.project);
    let project = c.project.trim_matches('/').replace('/', "%2F");
    let url = format!("{base}/api/v4/projects/{project}/pipelines");

    let mut query = vec![("per_page", "1"), ("order_by", "id"), ("sort", "desc")];
    if let Some(r) = &c.git_ref {
        query.push(("ref", r.as_str()));
    }
    if c.finished_only {
        query.push(("scope", "finished"));
    }

    let client = match client(timeout, c.insecure, true) {
        Ok(client) => client,
        Err(e) => return Outcome::down(describe(e)),
    };
    let mut req = client.get(&url).query(&query);
    if let Some(token) = c.token(defaults) {
        req = req.header("PRIVATE-TOKEN", token);
    }
    let resp = match req.send().await {
        Ok(resp) => resp,
        Err(e) => return Outcome::down(describe(e)).with_link(pipelines_page),
    };
    let code = resp.status();
    if !code.is_success() {
        let hint = match code.as_u16() {
            401 => " (check token)",
            404 => " (project not found or no access)",
            _ => "",
        };
        return Outcome::down(format!("GitLab API {code}{hint}")).with_link(pipelines_page);
    }
    let pipelines: Vec<Pipeline> = match resp.json().await {
        Ok(list) => list,
        Err(e) => return Outcome::down(describe(e)).with_link(pipelines_page),
    };
    let Some(p) = pipelines.into_iter().next() else {
        return Outcome::new(Status::Unknown, "no pipelines").with_link(pipelines_page);
    };

    let mut message = format!("#{} {}", p.id, p.status);
    if let Some(r) = &p.git_ref {
        message.push_str(&format!(" ({r})"));
    }
    Outcome::new(pipeline_status(&p.status), message).with_link(p.web_url.unwrap_or(pipelines_page))
}
