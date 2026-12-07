use crate::checks::Status;
use crate::config;
use crate::monitor::{self, CheckView, Snapshot};
use std::sync::Mutex;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, IconMenuItem, Menu, MenuBuilder, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, Wry};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_opener::OpenerExt;

const TRAY_ID: &str = "server-check";
const MAX_MESSAGE_CHARS: usize = 60;
const TRAY_ICON_PX: u32 = 36;
/// Menu icons: Windows draws the bitmap at its pixel size, macOS scales it to 18pt.
#[cfg(windows)]
const MENU_ICON_PX: u32 = 16;
#[cfg(not(windows))]
const MENU_ICON_PX: u32 = 36;

/// Signature of what the tray currently shows. Rebuilding a menu while it is open
/// closes it on macOS, so we only rebuild when the visible content changes.
#[derive(Default)]
pub struct TrayState(Mutex<String>);

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(dot_image(Status::Unknown, TRAY_ICON_PX))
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

pub fn show_dashboard_tab(app: &AppHandle, tab: &str) {
    show_dashboard(app);
    let _ = app.emit(monitor::NAVIGATE_TAB_EVENT, tab);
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
    let header = format!("{}/{} up", snap.up, snap.total);
    let lines: Vec<(Status, String)> = snap.checks.iter().map(check_line).collect();
    let title = (snap.show_title && snap.total > 0).then(|| format!("{}/{}", snap.up, snap.total));

    let autostart = app.autolaunch().is_enabled().unwrap_or(false);
    let signature = format!(
        "{:?} {header}\n{:?}\n{title:?}\n{}\n{autostart}\n{lines:?}",
        snap.overall, snap.config_error, snap.activity_unread
    );
    {
        let state = app.state::<TrayState>();
        let mut last = state.0.lock().unwrap_or_else(|e| e.into_inner());
        if *last == signature {
            return;
        }
        *last = signature;
    }

    let _ = tray.set_icon(Some(dot_image(snap.overall, TRAY_ICON_PX)));
    let _ = tray.set_icon_as_template(false);
    let _ = tray.set_title(title.as_deref());
    let _ = tray.set_tooltip(Some(format!("Server Check — {}/{} up", snap.up, snap.total)));
    match build_menu(
        app,
        (snap.overall, &header),
        snap.config_error.as_deref(),
        &lines,
        snap.activity_unread,
        autostart,
    ) {
        Ok(menu) => {
            let _ = tray.set_menu(Some(menu));
        }
        Err(e) => eprintln!("failed to build tray menu: {e}"),
    }
}

fn check_line(c: &CheckView) -> (Status, String) {
    let (status, message) = match (&c.result, c.enabled) {
        (_, false) => (Status::Unknown, "disabled".to_string()),
        (Some(r), true) => (r.status, truncate(&r.message, MAX_MESSAGE_CHARS)),
        (None, true) => (Status::Unknown, "checking…".to_string()),
    };
    (status, format!("{} — {message}", c.name))
}

fn truncate(s: &str, max: usize) -> String {
    let s = s.lines().next().unwrap_or_default();
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

/// Status is shown as a colored dot image rather than emoji: native Windows menus
/// render emoji in monochrome, which makes 🟢 and 🔴 look the same.
fn build_menu(
    app: &AppHandle,
    (overall, header): (Status, &str),
    error: Option<&str>,
    lines: &[(Status, String)],
    activity_unread: usize,
    autostart: bool,
) -> tauri::Result<Menu<Wry>> {
    let dot_item = |id: String, status: Status, text: &str, enabled: bool| {
        IconMenuItem::with_id(app, id, text, enabled, Some(dot_image(status, MENU_ICON_PX)), None::<&str>)
    };

    let mut menu = MenuBuilder::new(app).item(&dot_item("header".into(), overall, header, false)?);
    if let Some(err) = error {
        let text = format!("Config error: {}", truncate(err, MAX_MESSAGE_CHARS));
        menu = menu.item(&dot_item("config_error".into(), Status::Warn, &text, false)?);
    }
    menu = menu.separator();
    if lines.is_empty() {
        menu = menu.item(&MenuItem::with_id(app, "empty", "No checks configured", false, None::<&str>)?);
    }
    for (i, (status, line)) in lines.iter().enumerate() {
        menu = menu.item(&dot_item(format!("check:{i}"), *status, line, true)?);
    }
    let activity_label = if activity_unread > 0 {
        format!("GitLab Activity ({activity_unread})…")
    } else {
        "GitLab Activity…".into()
    };
    let autostart_item = CheckMenuItem::with_id(
        app,
        "autostart",
        "Launch at Startup",
        true,
        autostart,
        None::<&str>,
    )?;
    menu.separator()
        .text("check_now", "Check Now")
        .text("dashboard", "Open Dashboard…")
        .text("activity", activity_label)
        .text("edit_config", "Edit ~/.server-check.json…")
        .text("reload", "Reload Config")
        .separator()
        .item(&autostart_item)
        .separator()
        .text("quit", "Quit Server Check")
        .build()
}

fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "check_now" => monitor::trigger(app, None),
        "dashboard" => show_dashboard(app),
        "activity" => show_dashboard_tab(app, "activity"),
        "edit_config" => {
            if let Err(e) = open_config_file(app) {
                eprintln!("failed to open config: {e}");
            }
        }
        "reload" => {
            let _ = monitor::reload(app);
        }
        "autostart" => {
            let manager = app.autolaunch();
            let res = if manager.is_enabled().unwrap_or(false) {
                manager.disable()
            } else {
                manager.enable()
            };
            if let Err(e) = res {
                eprintln!("failed to toggle autostart: {e}");
            }
            monitor::publish(app);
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

/// A filled, anti-aliased status dot on a transparent `size`×`size` canvas.
fn dot_image(status: Status, size: u32) -> Image<'static> {
    let (r, g, b) = match status {
        Status::Up => (0x22, 0xc5, 0x5e),
        Status::Down => (0xef, 0x44, 0x44),
        Status::Warn => (0xea, 0xb3, 0x08),
        Status::Pending => (0x3b, 0x82, 0xf6),
        Status::Unknown => (0x9c, 0xa3, 0xaf),
    };
    let center = (size as f32 - 1.0) / 2.0;
    let radius = size as f32 * 0.3;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 - center).powi(2) + (y as f32 - center).powi(2)).sqrt();
            let alpha = (radius + 0.5 - d).clamp(0.0, 1.0);
            if alpha > 0.0 {
                let i = ((y * size + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[r, g, b, (alpha * 255.0) as u8]);
            }
        }
    }
    Image::new_owned(rgba, size, size)
}
