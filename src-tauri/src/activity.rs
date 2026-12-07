use crate::config::Config;
use serde::Serialize;
use std::collections::HashSet;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActivityItem {
    pub id: String,
    pub title: String,
    pub author: String,
    pub summary: String,
    pub link: Option<String>,
    pub updated: String,
    pub is_new: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivitySnapshot {
    pub enabled: bool,
    pub feed_url: Option<String>,
    pub running: bool,
    pub unread: usize,
    pub last_checked_at: Option<i64>,
    pub error: Option<String>,
    pub items: Vec<ActivityItem>,
}

pub struct ActivityState {
    pub enabled: bool,
    pub feed_url: Option<String>,
    pub running: bool,
    pub items: Vec<ActivityItem>,
    seen_ids: HashSet<String>,
    unread_ids: HashSet<String>,
    initialized: bool,
    next_run: Instant,
    pub last_checked_at: Option<i64>,
    pub error: Option<String>,
}

impl Default for ActivityState {
    fn default() -> Self {
        Self {
            enabled: false,
            feed_url: None,
            running: false,
            items: Vec::new(),
            seen_ids: HashSet::new(),
            unread_ids: HashSet::new(),
            initialized: false,
            next_run: Instant::now(),
            last_checked_at: None,
            error: None,
        }
    }
}

const USER_AGENT: &str = concat!("server-check/", env!("CARGO_PKG_VERSION"));

impl ActivityState {
    pub fn configure(&mut self, cfg: &Config) {
        let enabled = cfg.gitlab.activity_enabled();
        let feed_url = cfg.gitlab.activity_url();
        let url_changed = self.feed_url != feed_url;

        self.enabled = enabled;
        self.feed_url = feed_url;
        self.running = false;

        if !enabled {
            self.error = None;
            return;
        }
        if url_changed || !self.initialized {
            self.items.clear();
            self.seen_ids.clear();
            self.unread_ids.clear();
            self.initialized = false;
            self.last_checked_at = None;
            self.error = None;
            self.next_run = Instant::now();
        }
    }

    pub fn is_due(&self, now: Instant) -> bool {
        self.enabled && self.feed_url.is_some() && !self.running && self.next_run <= now
    }

    pub fn trigger(&mut self) {
        if self.enabled {
            self.next_run = Instant::now();
        }
    }

    pub fn apply_fetch(
        &mut self,
        mut items: Vec<ActivityItem>,
        checked_at: i64,
        interval: Duration,
    ) -> Vec<ActivityItem> {
        self.running = false;
        self.last_checked_at = Some(checked_at);
        self.error = None;
        self.next_run = Instant::now() + interval;

        let new_items = if !self.initialized {
            for item in &items {
                self.seen_ids.insert(item.id.clone());
            }
            self.initialized = true;
            Vec::new()
        } else {
            let mut fresh = Vec::new();
            for item in &items {
                if self.seen_ids.insert(item.id.clone()) {
                    self.unread_ids.insert(item.id.clone());
                    fresh.push(item.clone());
                }
            }
            fresh
        };

        for item in &mut items {
            item.is_new = self.unread_ids.contains(&item.id);
        }
        self.items = items;
        new_items
    }

    pub fn apply_error(&mut self, err: String, checked_at: i64, interval: Duration) {
        self.running = false;
        self.last_checked_at = Some(checked_at);
        self.error = Some(err);
        self.next_run = Instant::now() + interval;
    }

    pub fn mark_read(&mut self) -> bool {
        if self.unread_ids.is_empty() {
            return false;
        }
        self.unread_ids.clear();
        for item in &mut self.items {
            item.is_new = false;
        }
        true
    }

    pub fn unread_count(&self) -> usize {
        self.unread_ids.len()
    }

    pub fn snapshot(&self) -> ActivitySnapshot {
        ActivitySnapshot {
            enabled: self.enabled,
            feed_url: self.feed_url.clone(),
            running: self.running,
            unread: self.unread_ids.len(),
            last_checked_at: self.last_checked_at,
            error: self.error.clone(),
            items: self.items.clone(),
        }
    }
}

pub fn parse_atom(xml: &str) -> Result<Vec<ActivityItem>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("invalid XML: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "feed" {
        return Err(format!("expected <feed>, got <{}>", root.tag_name().name()));
    }

    let mut items = Vec::new();
    for entry in root.children().filter(|n| n.is_element() && n.tag_name().name() == "entry") {
        let id = child_text(entry, "id").unwrap_or_default();
        let title = child_text(entry, "title").unwrap_or_default();
        if id.is_empty() && title.is_empty() {
            continue;
        }
        let updated = child_text(entry, "updated").unwrap_or_default();
        let link = entry
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "link")
            .and_then(|n| n.attribute("href"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let author = entry
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "author")
            .and_then(|a| child_text(a, "name").or_else(|| child_text(a, "username")))
            .unwrap_or_default();
        let summary = entry
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "summary")
            .map(extract_summary)
            .unwrap_or_default();

        items.push(ActivityItem {
            id: if id.is_empty() {
                format!("{updated}:{title}")
            } else {
                id
            },
            title,
            author,
            summary,
            link,
            updated,
            is_new: false,
        });
    }
    Ok(items)
}

fn child_text(node: roxmltree::Node<'_, '_>, name: &str) -> Option<String> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == name)
        .map(collect_text)
        .filter(|s| !s.is_empty())
}

fn extract_summary(summary_node: roxmltree::Node<'_, '_>) -> String {
    if let Some(bq) = summary_node.descendants().find(|n| {
        n.is_element()
            && n.attribute("class")
                .is_some_and(|c| c.split_whitespace().any(|w| w == "blockquote"))
    }) {
        let text = collect_text(bq);
        if !text.is_empty() {
            return text;
        }
    }
    collect_text(summary_node)
}

fn collect_text(node: roxmltree::Node<'_, '_>) -> String {
    let mut out = String::new();
    for desc in node.descendants() {
        if desc.is_text() {
            if let Some(t) = desc.text() {
                for word in t.split_whitespace() {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(word);
                }
            }
        }
    }
    out
}

pub fn format_notification(new_items: &[ActivityItem]) -> Option<(String, String)> {
    let first = new_items.first()?;
    if new_items.len() == 1 {
        let body = if first.summary.is_empty() {
            first.title.clone()
        } else {
            format!("{}\n{}", first.title, first.summary)
        };
        Some(("GitLab Activity".into(), body))
    } else {
        let title = format!("GitLab Activity (+{})", new_items.len());
        let body = format!("{} 외 {}건", first.title, new_items.len() - 1);
        Some((title, body))
    }
}

pub async fn fetch(
    url: &str,
    token: Option<&str>,
    timeout: Duration,
    insecure: bool,
) -> Result<Vec<ActivityItem>, String> {
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .danger_accept_invalid_certs(insecure)
        .redirect(reqwest::redirect::Policy::limited(10))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| e.to_string())?;

    let mut req = client.get(url);
    if let Some(t) = token.filter(|t| !t.is_empty()) {
        if !url.contains("feed_token=") {
            req = req.header("PRIVATE-TOKEN", t);
        }
    }

    let resp = req
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    let code = resp.status();
    if !code.is_success() {
        let hint = match code.as_u16() {
            401 => " (check gitlab.token)",
            404 => " (feed not found)",
            _ => "",
        };
        return Err(format!("HTTP {code}{hint}"));
    }
    let body = resp
        .text()
        .await
        .map_err(|e| e.without_url().to_string())?;
    parse_atom(&body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;

    const SAMPLE_ATOM: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/">
<title>Activity</title>
<entry>
  <id>tag:121.140.193.37,2026-12-07:989</id>
  <link href="http://121.140.193.37:5000/kcab/kcab_adm/-/commit/6e392514"/>
  <title>김양희 pushed to project branch main at kcab / kcab_adm</title>
  <updated>2026-12-07T01:50:39Z</updated>
  <author>
    <username>yhkim</username>
    <name>김양희</name>
    <email/>
  </author>
  <summary type="xhtml">
    <div xmlns="http://www.w3.org/1999/xhtml">
      <p><strong>김양희</strong> <a href="http://example.com">(6e392514)</a></p>
      <div class="blockquote"><p dir="auto">design modify</p></div>
    </div>
  </summary>
</entry>
<entry>
  <id>tag:121.140.193.37,2026-12-07:988</id>
  <link href="http://121.140.193.37:5000/kcab/kcab_adm/-/compare/aaa...bbb"/>
  <title>손정식 pushed to project branch main at kcab / kcab_adm</title>
  <updated>2026-12-07T00:27:38Z</updated>
  <author>
    <username>jsson</username>
    <name>손정식</name>
    <email></email>
  </author>
  <summary type="xhtml">
    <div xmlns="http://www.w3.org/1999/xhtml">
      <div class="blockquote"><p dir="auto">Merge branch 'feature/intl-design-v05'</p></div>
      <p><i>... and 1 more commit</i></p>
    </div>
  </summary>
</entry>
</feed>"#;

    fn item(id: &str, title: &str, summary: &str) -> ActivityItem {
        ActivityItem {
            id: id.into(),
            title: title.into(),
            author: "tester".into(),
            summary: summary.into(),
            link: Some(format!("http://example.com/{id}")),
            updated: "2026-12-07T01:50:39Z".into(),
            is_new: false,
        }
    }

    #[test]
    fn parses_gitlab_atom_entries() {
        let items = parse_atom(SAMPLE_ATOM).unwrap();
        assert_eq!(items.len(), 2);

        assert_eq!(items[0].id, "tag:121.140.193.37,2026-12-07:989");
        assert_eq!(
            items[0].title,
            "김양희 pushed to project branch main at kcab / kcab_adm"
        );
        assert_eq!(items[0].author, "김양희");
        assert_eq!(items[0].summary, "design modify");
        assert_eq!(
            items[0].link.as_deref(),
            Some("http://121.140.193.37:5000/kcab/kcab_adm/-/commit/6e392514")
        );
        assert_eq!(items[0].updated, "2026-12-07T01:50:39Z");

        assert_eq!(items[1].id, "tag:121.140.193.37,2026-12-07:988");
        assert_eq!(items[1].summary, "Merge branch 'feature/intl-design-v05'");
    }

    #[test]
    fn handles_missing_summary_and_invalid_xml() {
        let minimal = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>id-1</id>
    <title>Opened issue</title>
    <updated>2026-12-07T01:00:00Z</updated>
    <author><username>enki</username></author>
  </entry>
</feed>"#;
        let items = parse_atom(minimal).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].author, "enki");
        assert_eq!(items[0].summary, "");
        assert_eq!(items[0].link, None);

        assert!(parse_atom("<feed><broken>").is_err());
    }

    #[test]
    fn first_fetch_does_not_notify_and_subsequent_new_entries_do() {
        let mut state = ActivityState::default();
        let interval = Duration::from_secs(60);

        let first = state.apply_fetch(
            vec![item("2", "second", "s2"), item("1", "first", "s1")],
            1000,
            interval,
        );
        assert!(first.is_empty());
        assert_eq!(state.snapshot().unread, 0);

        let second = state.apply_fetch(
            vec![
                item("3", "third", "s3"),
                item("2", "second", "s2"),
                item("1", "first", "s1"),
            ],
            2000,
            interval,
        );
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].id, "3");

        let snap = state.snapshot();
        assert_eq!(snap.unread, 1);
        assert!(snap.items[0].is_new);
        assert!(!snap.items[1].is_new);

        assert!(state.mark_read());
        let after_read = state.snapshot();
        assert_eq!(after_read.unread, 0);
        assert!(!after_read.items[0].is_new);
        assert!(!state.mark_read());
    }

    #[test]
    fn error_preserves_seen_ids_and_url_change_resets_baseline() {
        let mut state = ActivityState::default();
        let interval = Duration::from_secs(60);

        let cfg1 =
            config::parse(r#"{"gitlab":{"url":"http://127.0.0.1:5000","token":"t1"}}"#).unwrap();
        state.configure(&cfg1);
        state.apply_fetch(vec![item("1", "first", "")], 1000, interval);

        // Transient error keeps seen_ids intact so recovery does not re-notify old items.
        state.apply_error("HTTP 502".into(), 2000, interval);
        assert_eq!(state.snapshot().error.as_deref(), Some("HTTP 502"));
        let recovered = state.apply_fetch(vec![item("1", "first", "")], 3000, interval);
        assert!(recovered.is_empty());
        assert_eq!(state.snapshot().error, None);

        // Changing feed URL resets baseline so first fetch on new URL does not spam notifications.
        let cfg2 =
            config::parse(r#"{"gitlab":{"url":"http://127.0.0.1:6000","token":"t1"}}"#).unwrap();
        state.configure(&cfg2);
        let new_feed = state.apply_fetch(vec![item("99", "other server", "")], 4000, interval);
        assert!(new_feed.is_empty());
        assert_eq!(state.snapshot().unread, 0);
    }

    #[test]
    fn formats_single_and_batch_notifications() {
        assert_eq!(format_notification(&[]), None);

        let one = format_notification(&[item("1", "김양희 pushed to main", "design modify")]);
        assert_eq!(
            one,
            Some((
                "GitLab Activity".into(),
                "김양희 pushed to main\ndesign modify".into()
            ))
        );

        let many = format_notification(&[
            item("3", "김양희 pushed to main", "design modify"),
            item("2", "손정식 pushed to main", "merge"),
            item("1", "최성빈 pushed to main", "fix"),
        ]);
        assert_eq!(
            many,
            Some((
                "GitLab Activity (+3)".into(),
                "김양희 pushed to main 외 2건".into()
            ))
        );
    }
}
