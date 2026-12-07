# GitLab Activity Feed & Notification Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a GitLab project activity Atom feed viewer (`Activity` tab, openable directly from the tray menu) and OS notifications when new feed entries arrive.

**Architecture:** Extend `GitlabDefaults` in `config.rs` with an optional `activity` block that reuses `gitlab.url` and `gitlab.token` (`PRIVATE-TOKEN` header) to poll `{url}/dashboard/projects.atom`. Add a focused `src-tauri/src/activity.rs` module for Atom XML parsing (`roxmltree`), seen/unread tracking, and HTTP fetching; drive it from the existing 1-second loop and config reload in `monitor.rs`. Surface `GitLab Activity…` in `tray.rs` (jumping straight to the `Activity` tab via a `navigate-tab` event) and render the feed list in `ui/`.

**Tech Stack:** Rust, Tauri 2, `reqwest`, `roxmltree`, `tauri-plugin-notification`, static HTML/CSS/JS (`ui/`).

**Spec:** [2026-12-07-gitlab-activity-design.md](../specs/2026-12-07-gitlab-activity-design.md)

## Global Constraints
- Frontend remains static files in `ui/` with no Node/bundler build step.
- Never hardcode credentials or feed tokens in source files; read only from `~/.server-check.json`.
- Maintain full backward compatibility with existing `~/.server-check.json` files that do not specify `gitlab.activity`.
- All Git commit messages must be in Korean following Conventional Commits (`feat:`, `fix:`, `docs:`, etc.).

## Review Focus
- **First-load notification storm:** Initial fetch must populate the seen set without firing OS notifications; only entries appearing on subsequent polls trigger notifications.
- **Malformed or partial Atom XML:** Missing `<summary>`, empty `<email/>`, HTML entities inside XHTML summaries, or invalid XML must never panic; invalid XML returns a readable error shown in the UI banner.
- **Batch burst of new entries:** Multiple new entries arriving in one poll must be consolidated into a single OS notification (`{latest} 외 N건`) rather than spamming N popups.
- **Config reload with changed feed URL:** Changing `gitlab.url` or `gitlab.activity.url` must reset the baseline seen set so the new feed does not spam notifications on its first fetch.
- **HTTP 401/network failure recovery:** A transient fetch failure must surface the error in the Activity tab without wiping the seen set (so recovery does not re-notify old items).

---

### Task 1: Add `gitlab.activity` Config Schema and Validation

**Files:**
- Modify: `src-tauri/src/config.rs`

**Interfaces:**
- Produces:
  - `pub struct GitlabActivityConfig { pub enabled: Option<bool>, pub interval_secs: Option<u64>, pub notify: Option<bool>, pub url: Option<String>, pub insecure: bool }`
  - `GitlabDefaults::activity: GitlabActivityConfig`
  - `GitlabDefaults::activity_enabled(&self) -> bool`
  - `GitlabDefaults::activity_url(&self) -> Option<String>`
  - `GitlabDefaults::resolved_token(&self) -> Option<String>`

- [ ] **Step 1: Write failing unit tests in `src-tauri/src/config.rs`**

Add tests inside `mod tests` in `src-tauri/src/config.rs`:
```rust
#[test]
fn gitlab_activity_defaults_and_overrides() {
    // Existing config without `activity` key still parses; disabled when token is empty.
    let cfg = parse(DEFAULT_CONFIG).unwrap();
    assert!(!cfg.gitlab.activity_enabled());

    // Auto-enabled when gitlab.url and gitlab.token are both present.
    let auto = parse(r#"{"gitlab":{"url":"http://127.0.0.1:5000/","token":"glpat-abc"}}"#).unwrap();
    assert!(auto.gitlab.activity_enabled());
    assert_eq!(
        auto.gitlab.activity_url().as_deref(),
        Some("http://127.0.0.1:5000/dashboard/projects.atom")
    );

    // Explicit disable overrides auto-enable.
    let off = parse(r#"{"gitlab":{"url":"http://127.0.0.1:5000","token":"glpat-abc","activity":{"enabled":false}}}"#).unwrap();
    assert!(!off.gitlab.activity_enabled());

    // Custom activity.url works even without gitlab.token.
    let custom = parse(r#"{"gitlab":{"activity":{"url":"http://127.0.0.1:5000/custom.atom"}}}"#).unwrap();
    assert!(custom.gitlab.activity_enabled());
    assert_eq!(
        custom.gitlab.activity_url().as_deref(),
        Some("http://127.0.0.1:5000/custom.atom")
    );

    // Invalid activity.url scheme is rejected.
    let bad = parse(r#"{"gitlab":{"activity":{"url":"ftp://example.com/feed.atom"}}}"#);
    assert!(bad.is_err());
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd src-tauri; cargo test gitlab_activity_defaults_and_overrides`
Expected: FAIL (missing `activity_enabled` / `activity_url` methods).

- [ ] **Step 3: Implement `GitlabActivityConfig` and `GitlabDefaults` helpers in `src-tauri/src/config.rs`**

Add `GitlabActivityConfig` (`#[derive(Debug, Clone, Default, PartialEq, Deserialize)]`), add `#[serde(default)] pub activity: GitlabActivityConfig` to `GitlabDefaults`, implement `resolved_token`, `activity_url`, and `activity_enabled` on `GitlabDefaults`, and validate `cfg.gitlab.activity.url` in `config::parse` to require `http://` or `https://` when non-empty.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd src-tauri; cargo test`
Expected: All tests in `config::tests` pass.

- [ ] **Step 5: Commit**

```powershell
git add src-tauri/src/config.rs
git commit -m "feat: gitlab.activity 설정 스키마 및 검증 추가"
```

---

### Task 2: Atom Feed Parser, State Tracking, and Notification Formatting

**Files:**
- Modify: `src-tauri/Cargo.toml`
- Create: `src-tauri/src/activity.rs`
- Modify: `src-tauri/src/main.rs` (add `mod activity;`)

**Interfaces:**
- Produces:
  - `pub struct ActivityItem { pub id: String, pub title: String, pub author: String, pub summary: String, pub link: Option<String>, pub updated: String, pub is_new: bool }`
  - `pub struct ActivitySnapshot { pub enabled: bool, pub feed_url: Option<String>, pub running: bool, pub unread: usize, pub last_checked_at: Option<i64>, pub error: Option<String>, pub items: Vec<ActivityItem> }`
  - `pub struct ActivityState` with methods:
    - `pub fn configure(&mut self, cfg: &Config)`
    - `pub fn is_due(&self, now: Instant) -> bool`
    - `pub fn trigger(&mut self)`
    - `pub fn apply_fetch(&mut self, items: Vec<ActivityItem>, checked_at: i64, interval: Duration) -> Vec<ActivityItem>`
    - `pub fn apply_error(&mut self, err: String, checked_at: i64, interval: Duration)`
    - `pub fn mark_read(&mut self) -> bool`
    - `pub fn snapshot(&self) -> ActivitySnapshot`
  - `pub fn parse_atom(xml: &str) -> Result<Vec<ActivityItem>, String>`
  - `pub fn format_notification(new_items: &[ActivityItem]) -> Option<(String, String)>`
  - `pub async fn fetch(url: &str, token: Option<&str>, timeout: Duration, insecure: bool) -> Result<Vec<ActivityItem>, String>`

- [ ] **Step 1: Add `roxmltree = "0.20"` to `src-tauri/Cargo.toml` and create `src-tauri/src/activity.rs` with failing unit tests**

Write unit tests in `src-tauri/src/activity.rs` covering:
1. `parses_gitlab_atom_entries`: parses sample GitLab Atom XML containing commit blockquote summary, multi-commit compare summary, empty `<email/>`, `<link href="..."/>`, `<author><name>`, `<updated>`. Asserts `id`, `title`, `author`, `link`, `updated`, and cleaned `summary` text.
2. `handles_missing_summary_and_invalid_xml`: entry without `<summary>` parses with empty `summary`; invalid XML returns `Err`.
3. `first_fetch_does_not_notify_and_subsequent_new_entries_do`: first `apply_fetch([a, b])` returns empty `new_items` and `unread == 0`; second `apply_fetch([c, a, b])` returns `[c]`, sets `unread == 1`, marks `c.is_new == true`; `mark_read()` resets `unread == 0` and clears `is_new`.
4. `error_preserves_seen_ids_and_url_change_resets_baseline`: `apply_error` keeps `initialized == true` and `seen_ids` intact; `configure` with a new URL resets `initialized` so the next fetch does not notify.
5. `formats_single_and_batch_notifications`: 1 item returns `("GitLab Activity", body)` with title + summary; 3 items returns `("GitLab Activity (+3)", "{first.title} 외 2건")`; empty slice returns `None`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd src-tauri; cargo test activity::tests`
Expected: FAIL (unimplemented stubs).

- [ ] **Step 3: Implement `src-tauri/src/activity.rs`**

Implement:
- `parse_atom`: uses `roxmltree::Document::parse(xml)`, iterates child elements with `tag_name().name() == "entry"`, extracts `id`, `title`, `updated`, `link` (`href` attribute), `author` (`name` child, fallback `username`), and `summary` (prefer text inside `.blockquote` element if present, otherwise collapse whitespace of all text descendants).
- `ActivityState`: tracks `enabled`, `feed_url`, `items`, `seen_ids`, `unread_ids`, `initialized`, `running`, `next_run`, `last_checked_at`, `error`. In `configure`, if `feed_url` changes, clear `seen_ids`, `unread_ids`, `items`, and set `initialized = false`, `next_run = Instant::now()`.
- `format_notification`: single vs batch consolidation.
- `fetch`: builds `reqwest::Client` with timeout + `danger_accept_invalid_certs(insecure)` + `USER_AGENT`, sends `PRIVATE-TOKEN` header when `token` is `Some` and `!url.contains("feed_token=")`, checks HTTP status (with 401 hint), parses body with `parse_atom`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd src-tauri; cargo test`
Expected: All `config::tests` and `activity::tests` pass.

- [ ] **Step 5: Commit**

```powershell
git add src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/src/activity.rs src-tauri/src/main.rs
git commit -m "feat: GitLab Atom 피드 파서 및 새 항목 감지 상태 구현"
```

---

### Task 3: Integrate Activity Poller, Commands, and Tray Shortcut

**Files:**
- Modify: `src-tauri/src/monitor.rs`
- Modify: `src-tauri/src/commands.rs`
- Modify: `src-tauri/src/tray.rs`
- Modify: `src-tauri/src/main.rs`

**Interfaces:**
- Consumes: `activity::{ActivityState, ActivitySnapshot, fetch, format_notification}` from Task 2, `config::GitlabDefaults::{activity_enabled, activity_url, resolved_token}` from Task 1.
- Produces:
  - Events: `ACTIVITY_EVENT = "activity-updated"` (payload `ActivitySnapshot`), `NAVIGATE_TAB_EVENT = "navigate-tab"` (payload `&str`, e.g. `"activity"`).
  - Tauri commands: `get_activity`, `refresh_activity`, `mark_activity_read`.
  - Tray menu item `"activity"` labeled `"GitLab Activity…"` (or `"GitLab Activity (N)…"` when `unread > 0`).

- [ ] **Step 1: Wire `ActivityState` into `monitor.rs`**

In `src-tauri/src/monitor.rs`:
- Add `pub activity: ActivityState` to `Monitor` and `pub activity_unread: usize` to `Snapshot` (so `tray::refresh` automatically reflects unread count in the menu signature and label).
- Add `pub const ACTIVITY_EVENT: &str = "activity-updated";` and `pub const NAVIGATE_TAB_EVENT: &str = "navigate-tab";`.
- In `reload`: call `m.activity.configure(cfg)` and emit `ACTIVITY_EVENT` in `publish`.
- Add `pub fn trigger_activity(app: &AppHandle)` and `pub fn mark_activity_read(app: &AppHandle)` (which publishes updated snapshot + activity snapshot).
- In `start` 1-second tick loop: check `m.activity.is_due(now)`. When due, mark `m.activity.running = true`, capture `(url, token, timeout, insecure, interval, notify, generation)`, publish, and spawn an async task calling `activity::fetch(...)`. On completion, verify `generation`, call `apply_fetch` or `apply_error`, fire OS notification via `app.notification()` when `notify && !new_items.is_empty()`, and call `publish`.

- [ ] **Step 2: Add Tauri commands in `commands.rs` and register in `main.rs`**

Add `get_activity`, `refresh_activity`, `mark_activity_read` in `src-tauri/src/commands.rs` and register all three in `tauri::generate_handler![...]` in `src-tauri/src/main.rs`.

- [ ] **Step 3: Add `GitLab Activity…` tray menu item and tab navigation in `tray.rs`**

In `src-tauri/src/tray.rs`:
- Add `pub fn show_dashboard_tab(app: &AppHandle, tab: &str)`: calls `show_dashboard(app)` and emits `monitor::NAVIGATE_TAB_EVENT` with `tab`.
- Include `snap.activity_unread` in the tray `signature`.
- Add menu item `"activity"` right below `"dashboard"` (`Open Dashboard…`): label `"GitLab Activity…"` when `unread == 0`, or `format!("GitLab Activity ({unread})…")` when `unread > 0`.
- In `on_menu`, handle `"activity" => show_dashboard_tab(app, "activity")`.

- [ ] **Step 4: Verify build and tests**

Run: `cd src-tauri; cargo test`
Expected: Compiles with zero warnings and all tests pass.

- [ ] **Step 5: Commit**

```powershell
git add src-tauri/src/monitor.rs src-tauri/src/commands.rs src-tauri/src/tray.rs src-tauri/src/main.rs
git commit -m "feat: Activity 백그라운드 폴링, 알림 및 트레이 바로가기 연동"
```

---

### Task 4: Add `Activity` Tab UI and Update Example Config / Docs

**Files:**
- Modify: `ui/index.html`
- Modify: `ui/main.js`
- Modify: `ui/style.css`
- Modify: `server-check.example.json`
- Modify: `README.md`

**Interfaces:**
- Consumes: Tauri commands `get_activity`, `refresh_activity`, `mark_activity_read`, `open_link`; events `activity-updated`, `navigate-tab`.

- [ ] **Step 1: Add `Activity` tab markup in `ui/index.html`**

- Add `<button class="tab" data-tab="activity">Activity <span id="activity-badge" class="badge hidden"></span></button>` in `<nav>` between `Status` and `Config`.
- Add `<section id="tab-activity" class="panel hidden">` containing:
  - Top bar (`.activity-bar`) with feed URL/status, last checked timestamp (`data-checked`), and `↻ Refresh` button (`#btn-refresh-activity`).
  - Error banner (`#activity-error.banner.hidden`).
  - Feed list container (`<div id="activity-list" class="activity-list"></div>`) and empty/disabled hint (`<p id="activity-empty" class="muted hidden"></p>`).

- [ ] **Step 2: Add `Activity` rendering, events, and read-marking in `ui/main.js`**

- Track `let activitySnap = null;` and `let activeTab = "status";`.
- Implement `renderActivity()`:
  - Updates `#activity-badge` with `activitySnap.unread` (hidden when 0).
  - Shows error banner if `activitySnap.error`.
  - Shows disabled message if `!activitySnap.enabled` ("Configure `gitlab.url` and `gitlab.token` in the Config tab to enable GitLab Activity.") or empty message if `items.length === 0`.
  - Renders each `ActivityItem` card with `is_new` highlight dot/class, clickable title (`data-link`), author, relative/formatted `updated` timestamp, and summary text.
- Extend `showTab(name)` to toggle `#tab-activity`, update `activeTab`, and call `invoke("mark_activity_read")` when `name === "activity"` and `activitySnap?.unread > 0`.
- Listen to `"activity-updated"` (update `activitySnap`, render, and if `activeTab === "activity" && !document.hidden && activitySnap.unread > 0`, call `mark_activity_read`) and `"navigate-tab"` (call `showTab(ev.payload)`).
- Wire `#btn-refresh-activity` to `invoke("refresh_activity")` and click delegation on `#activity-list` for `[data-link]` -> `invoke("open_link", { url })`.
- Load initial `activitySnap = await invoke("get_activity")` in startup IIFE.

- [ ] **Step 3: Style the `Activity` tab in `ui/style.css`**

Add clean styles matching existing light/dark CSS variables for `.badge`, `.activity-bar`, `.activity-list`, `.activity-item`, `.activity-item.is-new`, `.activity-head`, `.activity-meta`, and `.activity-summary`.

- [ ] **Step 4: Update `server-check.example.json` and `README.md`**

Document `gitlab.activity` options in `server-check.example.json` and `README.md` (mentioning tray `GitLab Activity…` menu item, `Activity` tab, and new-entry OS notifications).

- [ ] **Step 5: Run full verification (`cargo test` and `cargo check`)**

Run: `cd src-tauri; cargo test; cargo check`
Expected: Compiles cleanly with zero errors/warnings and all unit tests pass.

- [ ] **Step 6: Commit**

```powershell
git add ui/index.html ui/main.js ui/style.css server-check.example.json README.md
git commit -m "feat: 대시보드 Activity 탭 UI 및 문서 업데이트"
```
