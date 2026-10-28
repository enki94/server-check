use crate::checks::{self, CheckResult, Status};
use crate::config::{self, CheckConfig, Config, MIN_INTERVAL_SECS};
use crate::tray;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

pub const STATUS_EVENT: &str = "status-updated";

pub struct Entry {
    pub check: CheckConfig,
    pub result: Option<CheckResult>,
    /// Last Up/Down/Warn status, used to detect transitions worth notifying.
    settled: Option<Status>,
    running: bool,
    next_run: Instant,
}

#[derive(Default)]
pub struct Monitor {
    pub config: Config,
    pub config_error: Option<String>,
    config_mtime: Option<SystemTime>,
    pub entries: Vec<Entry>,
    /// Bumped on every successful reload so in-flight results for old entries are dropped.
    generation: u64,
}

#[derive(Clone, Serialize)]
pub struct Snapshot {
    pub config_path: String,
    pub config_error: Option<String>,
    pub overall: Status,
    pub up: usize,
    pub total: usize,
    pub show_title: bool,
    pub checks: Vec<CheckView>,
}

#[derive(Clone, Serialize)]
pub struct CheckView {
    pub name: String,
    pub kind: &'static str,
    pub target: String,
    pub enabled: bool,
    pub running: bool,
    pub interval_secs: u64,
    pub result: Option<CheckResult>,
}

impl Monitor {
    fn interval(&self, check: &CheckConfig) -> Duration {
        Duration::from_secs(
            check
                .interval_secs
                .unwrap_or(self.config.interval_secs)
                .max(MIN_INTERVAL_SECS),
        )
    }

    pub fn snapshot(&self) -> Snapshot {
        let enabled: Vec<&Entry> = self.entries.iter().filter(|e| e.check.enabled).collect();
        let statuses: Vec<Status> = enabled
            .iter()
            .filter_map(|e| e.result.as_ref().map(|r| r.status))
            .collect();
        let overall = if statuses.contains(&Status::Down) {
            Status::Down
        } else if statuses.contains(&Status::Warn) {
            Status::Warn
        } else if statuses.contains(&Status::Up) {
            Status::Up
        } else {
            Status::Unknown
        };

        Snapshot {
            config_path: config::path().display().to_string(),
            config_error: self.config_error.clone(),
            overall,
            up: statuses.iter().filter(|s| **s == Status::Up).count(),
            total: enabled.len(),
            show_title: self.config.show_title,
            checks: self
                .entries
                .iter()
                .map(|e| CheckView {
                    name: e.check.name.clone(),
                    kind: e.check.kind.label(),
                    target: e.check.kind.target(),
                    enabled: e.check.enabled,
                    running: e.running,
                    interval_secs: self.interval(&e.check).as_secs(),
                    result: e.result.clone(),
                })
                .collect(),
        }
    }
}

pub fn lock(app: &AppHandle) -> MutexGuard<'_, Monitor> {
    app.state::<Mutex<Monitor>>()
        .inner()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Pushes the current state to the dashboard and the tray.
///
/// Checks finish on many threads at once; taking the snapshot and applying it on the
/// main thread keeps updates in order, so an older snapshot can never overwrite a newer one.
pub fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let snap = lock(&handle).snapshot();
        let _ = handle.emit(STATUS_EVENT, &snap);
        tray::refresh(&handle, &snap);
    });
}

/// (Re)loads the config file. On a parse error the previous checks keep running.
pub fn reload(app: &AppHandle) -> Result<(), String> {
    let path = config::path();
    let mtime = config::mtime(&path);
    let loaded = config::load_or_init(&path);
    {
        let mut m = lock(app);
        // Re-read the mtime: load_or_init may have just created the file.
        m.config_mtime = config::mtime(&path).or(mtime);
        match &loaded {
            Ok(cfg) => {
                let mut old: HashMap<String, Entry> = m
                    .entries
                    .drain(..)
                    .map(|e| (e.check.name.clone(), e))
                    .collect();
                let now = Instant::now();
                m.entries = cfg
                    .checks
                    .iter()
                    .map(|c| match old.remove(&c.name) {
                        // Unchanged check: keep its history and schedule.
                        Some(prev) if prev.check == *c => Entry { running: false, ..prev },
                        _ => Entry {
                            check: c.clone(),
                            result: None,
                            settled: None,
                            running: false,
                            next_run: now,
                        },
                    })
                    .collect();
                if m.config.timeout_secs != cfg.timeout_secs || m.config.gitlab != cfg.gitlab {
                    m.entries.iter_mut().for_each(|e| e.next_run = now);
                }
                m.config = cfg.clone();
                m.config_error = None;
                m.generation += 1;
            }
            Err(e) => m.config_error = Some(e.clone()),
        }
    }
    publish(app);
    loaded.map(|_| ())
}

/// Schedules the named check (or every check) to run on the next tick.
pub fn trigger(app: &AppHandle, name: Option<&str>) {
    let now = Instant::now();
    for e in lock(app).entries.iter_mut() {
        if name.is_none_or(|n| n == e.check.name) {
            e.next_run = now;
        }
    }
}

pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;

            let changed = {
                let m = lock(&app);
                config::mtime(&config::path()) != m.config_mtime
            };
            if changed {
                let _ = reload(&app);
            }

            let (due, cfg, generation) = {
                let mut m = lock(&app);
                let now = Instant::now();
                let due: Vec<(usize, CheckConfig)> = m
                    .entries
                    .iter_mut()
                    .enumerate()
                    .filter(|(_, e)| e.check.enabled && !e.running && e.next_run <= now)
                    .map(|(i, e)| {
                        e.running = true;
                        (i, e.check.clone())
                    })
                    .collect();
                (due, m.config.clone(), m.generation)
            };
            if due.is_empty() {
                continue;
            }
            publish(&app);
            for (idx, check) in due {
                let app = app.clone();
                let cfg = cfg.clone();
                tauri::async_runtime::spawn(async move {
                    let result = checks::run(&check, &cfg).await;
                    record(&app, idx, generation, result);
                });
            }
        }
    });
}

fn record(app: &AppHandle, idx: usize, generation: u64, result: CheckResult) {
    let notification = {
        let mut m = lock(app);
        if m.generation != generation {
            return;
        }
        let notify = m.config.notify;
        let Some(check) = m.entries.get(idx).map(|e| e.check.clone()) else {
            return;
        };
        let interval = m.interval(&check);
        let e = &mut m.entries[idx];
        e.running = false;
        e.next_run = Instant::now() + interval;

        let mut notification = None;
        if result.status.is_settled() {
            if let Some(prev) = e.settled.filter(|p| *p != result.status) {
                if notify {
                    notification = Some(transition_text(&check.name, prev, &result));
                }
            }
            e.settled = Some(result.status);
        }
        e.result = Some(result);
        notification
    };

    if let Some((title, body)) = notification {
        let _ = app.notification().builder().title(title).body(body).show();
    }
    publish(app);
}

fn transition_text(name: &str, prev: Status, result: &CheckResult) -> (String, String) {
    let title = match result.status {
        Status::Up if prev == Status::Down => format!("{} {name} recovered", Status::Up.emoji()),
        Status::Up => format!("{} {name} is OK", Status::Up.emoji()),
        Status::Down => format!("{} {name} is DOWN", Status::Down.emoji()),
        s => format!("{} {name} warning", s.emoji()),
    };
    (title, result.message.clone())
}
