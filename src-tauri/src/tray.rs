use crate::checks::Status;
use crate::config;
use crate::monitor::{self, CheckView, Snapshot};
use std::sync::Mutex;
use tauri::image::Image;
use tauri::menu::{Menu, MenuBuilder, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_opener::OpenerExt;

const TRAY_ID: &str = "server-check";
const MAX_MESSAGE_CHARS: usize = 60;

/// Signature of what the tray currently shows. Rebuilding a menu while it is open
/// closes it on macOS, so we only rebuild when the visible content changes.
#[derive(Default)]
pub struct TrayState(Mutex<String>);

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(status_icon(Status::Unknown))
        .icon_as_template(false)
        .tooltip("Server Check")
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
        .build(app)?;
    monitor::publish(app);
    Ok(())
}

pub fn show_dashboard(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

pub fn open_config_file(app: &AppHandle) -> Result<(), String> {
    app.opener()
        .open_path(config::path().to_string_lossy(), None::<&str>)
        .map_err(|e| e.to_string())
}

pub fn refresh(app: &AppHandle, snap: &Snapshot) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let header = format!("{} {}/{} up", snap.overall.emoji(), snap.up, snap.total);
    let lines: Vec<String> = snap.checks.iter().map(check_line).collect();
    let title = (snap.show_title && snap.total > 0).then(|| format!("{}/{}", snap.up, snap.total));

    let signature = format!("{header}\n{:?}\n{title:?}\n{}", snap.config_error, lines.join("\n"));
    {
        let state = app.state::<TrayState>();
        let mut last = state.0.lock().unwrap_or_else(|e| e.into_inner());
        if *last == signature {
            return;
        }
        *last = signature;
    }

    let _ = tray.set_icon(Some(status_icon(snap.overall)));
    let _ = tray.set_icon_as_template(false);
    let _ = tray.set_title(title.as_deref());
    let _ = tray.set_tooltip(Some(format!("Server Check — {}/{} up", snap.up, snap.total)));
    match build_menu(app, &header, snap.config_error.as_deref(), &lines) {
        Ok(menu) => {
            let _ = tray.set_menu(Some(menu));
        }
        Err(e) => eprintln!("failed to build tray menu: {e}"),
    }
}

fn check_line(c: &CheckView) -> String {
    let (emoji, message) = match (&c.result, c.enabled) {
        (_, false) => ("⚪", "disabled".to_string()),
        (Some(r), true) => (r.status.emoji(), truncate(&r.message, MAX_MESSAGE_CHARS)),
        (None, true) => ("⚪", "checking…".to_string()),
    };
    format!("{emoji} {} — {message}", c.name)
}

fn truncate(s: &str, max: usize) -> String {
    let s = s.lines().next().unwrap_or_default();
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

fn build_menu(app: &AppHandle, header: &str, error: Option<&str>, lines: &[String]) -> tauri::Result<Menu<Wry>> {
    let disabled = |id: &str, text: String| MenuItem::with_id(app, id, text, false, None::<&str>);

    let mut menu = MenuBuilder::new(app).item(&disabled("header", header.to_string())?);
    if let Some(err) = error {
        menu = menu.item(&disabled("config_error", format!("⚠️ Config error: {}", truncate(err, MAX_MESSAGE_CHARS)))?);
    }
    menu = menu.separator();
    if lines.is_empty() {
        menu = menu.item(&disabled("empty", "No checks configured".to_string())?);
    }
    for (i, line) in lines.iter().enumerate() {
        menu = menu.text(format!("check:{i}"), line);
    }
    menu.separator()
        .text("check_now", "Check Now")
        .text("dashboard", "Open Dashboard…")
        .text("edit_config", "Edit ~/.server-check.json…")
        .text("reload", "Reload Config")
        .separator()
        .text("quit", "Quit Server Check")
        .build()
}

fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "check_now" => monitor::trigger(app, None),
        "dashboard" => show_dashboard(app),
        "edit_config" => {
            if let Err(e) = open_config_file(app) {
                eprintln!("failed to open config: {e}");
            }
        }
        "reload" => {
            let _ = monitor::reload(app);
        }
        "quit" => app.exit(0),
        other => {
            let Some(idx) = other.strip_prefix("check:").and_then(|s| s.parse::<usize>().ok()) else {
                return;
            };
            let link = monitor::lock(app)
                .entries
                .get(idx)
                .and_then(|e| e.result.as_ref()?.link.clone());
            match link {
                Some(url) => {
                    let _ = app.opener().open_url(url, None::<&str>);
                }
                None => show_dashboard(app),
            }
        }
    }
}

/// A filled, anti-aliased status dot.
fn status_icon(status: Status) -> Image<'static> {
    const SIZE: u32 = 36;
    let (r, g, b) = match status {
        Status::Up => (0x22, 0xc5, 0x5e),
        Status::Down => (0xef, 0x44, 0x44),
        Status::Warn => (0xea, 0xb3, 0x08),
        Status::Pending => (0x3b, 0x82, 0xf6),
        Status::Unknown => (0x9c, 0xa3, 0xaf),
    };
    let center = (SIZE as f32 - 1.0) / 2.0;
    let radius = SIZE as f32 * 0.3;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let d = ((x as f32 - center).powi(2) + (y as f32 - center).powi(2)).sqrt();
            let alpha = (radius + 0.5 - d).clamp(0.0, 1.0);
            if alpha > 0.0 {
                let i = ((y * SIZE + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[r, g, b, (alpha * 255.0) as u8]);
            }
        }
    }
    Image::new_owned(rgba, SIZE, SIZE)
}
