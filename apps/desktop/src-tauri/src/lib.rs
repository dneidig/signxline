//! The signxline desktop app.
#![forbid(unsafe_code)]

mod log;
mod settings;

use settings::SettingsStore;
use tauri::{AppHandle, Manager, Runtime};

/// Opens the window and returns when the app is closed.
pub fn run() -> tauri::Result<()> {
    tauri::Builder::default()
        .setup(|app| {
            start(app.handle());
            Ok(())
        })
        .run(tauri::generate_context!())
}

/// Starts the log and loads the settings. Neither can stop the app: without a
/// folder it runs without a log, or with the default settings.
fn start<R: Runtime>(app: &AppHandle<R>) {
    if let Ok(dir) = app.path().app_log_dir() {
        log::init(&dir);
    }
    tracing::info!("signxline {} started", app.package_info().version);

    let settings = match app.path().app_config_dir() {
        Ok(dir) => SettingsStore::open(&dir),
        Err(_) => {
            tracing::warn!("there is no configuration folder; settings can't be saved");
            SettingsStore::without_folder()
        }
    };
    app.manage(settings);
}
