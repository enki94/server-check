use crate::activity::ActivitySnapshot;
use crate::config;
use crate::monitor::{self, Snapshot};
use crate::tray;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub fn get_snapshot(app: AppHandle) -> Snapshot {
    monitor::lock(&app).snapshot()
}

#[tauri::command]
pub fn check_now(app: AppHandle, name: Option<String>) {
    monitor::trigger(&app, name.as_deref());
}

#[tauri::command]
pub fn reload_config(app: AppHandle) -> Result<(), String> {
    monitor::reload(&app)
}

#[tauri::command]
pub fn read_config() -> Result<String, String> {
    let path = config::path();
    std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Validates before writing so a typo in the dashboard editor never breaks the file.
#[tauri::command]
pub fn save_config(app: AppHandle, text: String) -> Result<(), String> {
    config::parse(&text)?;
    config::write(&config::path(), &text)?;
    monitor::reload(&app)
}

#[tauri::command]
pub fn open_config_file(app: AppHandle) -> Result<(), String> {
    tray::open_config_file(&app)
}

#[tauri::command]
pub fn open_link(app: AppHandle, url: String) -> Result<(), String> {
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("only http:// and https:// links are allowed".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_activity(app: AppHandle) -> ActivitySnapshot {
    monitor::lock(&app).activity_snapshot()
}

#[tauri::command]
pub fn refresh_activity(app: AppHandle) {
    monitor::trigger_activity(&app);
}

#[tauri::command]
pub fn mark_activity_read(app: AppHandle) {
    monitor::mark_activity_read(&app);
}
