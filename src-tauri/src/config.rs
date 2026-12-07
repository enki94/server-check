use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const MIN_INTERVAL_SECS: u64 = 5;

const DEFAULT_CONFIG: &str = r#"{
  "interval_secs": 60,
  "timeout_secs": 10,
  "notify": true,
  "show_title": true,
  "gitlab": {
    "url": "https://gitlab.com",
    "token": ""
  },
  "checks": [
    {
      "name": "Example Web",
      "type": "http",
      "url": "https://example.com",
      "expected_status": [200],
      "contains": "Example Domain"
    },
    {
      "name": "Cloudflare DNS",
      "type": "tcp",
      "host": "1.1.1.1",
      "port": 53
    },
    {
      "name": "GitLab main pipeline",
      "type": "gitlab_pipeline",
      "enabled": false,
      "project": "group/project",
      "ref": "main"
    }
  ]
}
"#;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Config {
    #[serde(default = "default_interval")]
    pub interval_secs: u64,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    #[serde(default = "default_true")]
    pub notify: bool,
    /// macOS: show "up/total" text next to the menu bar icon.
    #[serde(default = "default_true")]
    pub show_title: bool,
    #[serde(default)]
    pub gitlab: GitlabDefaults,
    #[serde(default)]
    pub checks: Vec<CheckConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interval_secs: default_interval(),
            timeout_secs: default_timeout(),
            notify: true,
            show_title: true,
            gitlab: GitlabDefaults::default(),
            checks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct GitlabDefaults {
    pub url: Option<String>,
    pub token: Option<String>,
    pub token_env: Option<String>,
    #[serde(default)]
    pub activity: GitlabActivityConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct GitlabActivityConfig {
    pub enabled: Option<bool>,
    pub interval_secs: Option<u64>,
    pub notify: Option<bool>,
    pub url: Option<String>,
    #[serde(default)]
    pub insecure: bool,
}

impl GitlabDefaults {
    pub fn resolved_token(&self) -> Option<String> {
        resolve_token(&self.token, &self.token_env)
    }

    pub fn activity_url(&self) -> Option<String> {
        if let Some(u) = self.activity.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return Some(u.to_string());
        }
        let base = self.url.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
        Some(format!("{}/dashboard/projects.atom", base.trim_end_matches('/')))
    }

    pub fn activity_enabled(&self) -> bool {
        if let Some(enabled) = self.activity.enabled {
            return enabled && self.activity_url().is_some();
        }
        let has_custom_url = self
            .activity
            .url
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        has_custom_url || (self.activity_url().is_some() && self.resolved_token().is_some())
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CheckConfig {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub interval_secs: Option<u64>,
    pub timeout_secs: Option<u64>,
    #[serde(flatten)]
    pub kind: CheckKind,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CheckKind {
    Http(HttpCheck),
    Tcp(TcpCheck),
    GitlabPipeline(GitlabPipelineCheck),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HttpCheck {
    pub url: String,
    #[serde(default = "default_method")]
    pub method: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    pub body: Option<String>,
    /// Accepted status codes. Empty means any 2xx/3xx.
    #[serde(default)]
    pub expected_status: Vec<u16>,
    /// Response body must contain this string.
    pub contains: Option<String>,
    /// Skip TLS certificate verification.
    #[serde(default)]
    pub insecure: bool,
    #[serde(default = "default_true")]
    pub follow_redirects: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TcpCheck {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GitlabPipelineCheck {
    /// Project path ("group/project") or numeric id.
    pub project: String,
    #[serde(rename = "ref")]
    pub git_ref: Option<String>,
    /// Overrides `gitlab.url`.
    pub url: Option<String>,
    pub token: Option<String>,
    pub token_env: Option<String>,
    /// Ignore running/pending pipelines and report the latest finished one.
    #[serde(default)]
    pub finished_only: bool,
    #[serde(default)]
    pub insecure: bool,
}

impl CheckKind {
    pub fn label(&self) -> &'static str {
        match self {
            CheckKind::Http(_) => "HTTP",
            CheckKind::Tcp(_) => "TCP",
            CheckKind::GitlabPipeline(_) => "GitLab",
        }
    }

    pub fn target(&self) -> String {
        match self {
            CheckKind::Http(h) => format!("{} {}", h.method.to_ascii_uppercase(), h.url),
            CheckKind::Tcp(t) => format!("{}:{}", t.host, t.port),
            CheckKind::GitlabPipeline(g) => match &g.git_ref {
                Some(r) => format!("{} @ {}", g.project, r),
                None => g.project.clone(),
            },
        }
    }
}

impl GitlabPipelineCheck {
    pub fn base_url<'a>(&'a self, defaults: &'a GitlabDefaults) -> &'a str {
        self.url
            .as_deref()
            .or(defaults.url.as_deref())
            .unwrap_or("https://gitlab.com")
            .trim_end_matches('/')
    }

    pub fn token(&self, defaults: &GitlabDefaults) -> Option<String> {
        resolve_token(&self.token, &self.token_env)
            .or_else(|| resolve_token(&defaults.token, &defaults.token_env))
    }
}

fn resolve_token(token: &Option<String>, env: &Option<String>) -> Option<String> {
    token
        .clone()
        .filter(|t| !t.is_empty())
        .or_else(|| env.as_ref().and_then(|k| std::env::var(k).ok()))
        .filter(|t| !t.is_empty())
}

fn default_interval() -> u64 {
    60
}
fn default_timeout() -> u64 {
    10
}
fn default_true() -> bool {
    true
}
fn default_method() -> String {
    "GET".into()
}

/// `~/.server-check.json`, overridable with `SERVER_CHECK_CONFIG`.
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("SERVER_CHECK_CONFIG") {
        return PathBuf::from(p);
    }
    dirs::home_dir()
        .unwrap_or_default()
        .join(".server-check.json")
}

pub fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub fn parse(text: &str) -> Result<Config, String> {
    let cfg: Config = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if let Some(u) = cfg.gitlab.activity.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if !(u.starts_with("http://") || u.starts_with("https://")) {
            return Err("gitlab.activity.url must start with http:// or https://".into());
        }
    }
    let mut names = HashSet::new();
    for c in &cfg.checks {
        if c.name.trim().is_empty() {
            return Err("check with empty name".into());
        }
        if !names.insert(c.name.as_str()) {
            return Err(format!("duplicate check name: {}", c.name));
        }
        match &c.kind {
            CheckKind::Http(h) if !(h.url.starts_with("http://") || h.url.starts_with("https://")) => {
                return Err(format!("{}: url must start with http:// or https://", c.name));
            }
            CheckKind::Tcp(t) if t.host.trim().is_empty() => {
                return Err(format!("{}: host is empty", c.name));
            }
            CheckKind::GitlabPipeline(g) if g.project.trim().is_empty() => {
                return Err(format!("{}: project is empty", c.name));
            }
            _ => {}
        }
    }
    Ok(cfg)
}

/// Loads the config, creating it with example checks on first run.
pub fn load_or_init(path: &Path) -> Result<Config, String> {
    if !path.exists() {
        write(path, DEFAULT_CONFIG)?;
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&text)
}

/// Writes atomically and keeps the file private (it may hold tokens).
pub fn write(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_parses() {
        let cfg = parse(DEFAULT_CONFIG).unwrap();
        assert_eq!(cfg.checks.len(), 3);
        assert!(matches!(cfg.checks[2].kind, CheckKind::GitlabPipeline(_)));
        assert!(!cfg.checks[2].enabled);
    }

    #[test]
    fn rejects_duplicates_and_unknown_type() {
        let dup = r#"{"checks":[{"name":"a","type":"tcp","host":"x","port":1},{"name":"a","type":"tcp","host":"y","port":2}]}"#;
        assert!(parse(dup).unwrap_err().contains("duplicate"));
        let bad = r#"{"checks":[{"name":"a","type":"ftp"}]}"#;
        assert!(parse(bad).is_err());
    }

    #[test]
    fn gitlab_activity_defaults_and_overrides() {
        let cfg = parse(DEFAULT_CONFIG).unwrap();
        assert!(!cfg.gitlab.activity_enabled());

        let auto =
            parse(r#"{"gitlab":{"url":"http://127.0.0.1:5000/","token":"glpat-abc"}}"#).unwrap();
        assert!(auto.gitlab.activity_enabled());
        assert_eq!(
            auto.gitlab.activity_url().as_deref(),
            Some("http://127.0.0.1:5000/dashboard/projects.atom")
        );

        let off = parse(
            r#"{"gitlab":{"url":"http://127.0.0.1:5000","token":"glpat-abc","activity":{"enabled":false}}}"#,
        )
        .unwrap();
        assert!(!off.gitlab.activity_enabled());

        let custom = parse(
            r#"{"gitlab":{"activity":{"url":"http://127.0.0.1:5000/custom.atom"}}}"#,
        )
        .unwrap();
        assert!(custom.gitlab.activity_enabled());
        assert_eq!(
            custom.gitlab.activity_url().as_deref(),
            Some("http://127.0.0.1:5000/custom.atom")
        );

        let bad = parse(r#"{"gitlab":{"activity":{"url":"ftp://example.com/feed.atom"}}}"#);
        assert!(bad.is_err());
    }
}
