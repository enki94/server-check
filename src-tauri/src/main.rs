#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod checks;
mod commands;
mod config;
mod monitor;
mod tray;

use std::sync::Mutex;
use tauri::{RunEvent, WindowEvent};

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(Mutex::new(monitor::Monitor::default()))
        .manage(tray::TrayState::default())
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::check_now,
            commands::reload_config,
            commands::read_config,
            commands::save_config,
            commands::open_config_file,
            commands::open_link,
            commands::get_activity,
            commands::refresh_activity,
            commands::mark_activity_read,
        ])
        .setup(|app| {
            // Menu bar only: no Dock icon.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            if let Err(e) = monitor::reload(app.handle()) {
                eprintln!("config error: {e}");
            }
            tray::init(app.handle())?;
            monitor::start(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the dashboard only hides it; the app lives in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            if let RunEvent::ExitRequested { api, code, .. } = event {
                // Keep running with no windows open; only the Quit menu item exits.
                if code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}
