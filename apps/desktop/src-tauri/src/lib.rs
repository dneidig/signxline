//! The signxline desktop app.
#![forbid(unsafe_code)]

/// Opens the window and returns when the app is closed.
pub fn run() -> tauri::Result<()> {
    tauri::Builder::default().run(tauri::generate_context!())
}
