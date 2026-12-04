//! What the page can call. A new command also goes into `configure`, `build.rs`,
//! `capabilities/main.json` and `src/api.ts`.
//!
//! The errors are for developers. The page has its own text for each command
//! that fails.

use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use tauri::{AppHandle, Runtime, State};

use crate::settings::SettingsStore;

/// The release that always links to the current version.
pub(crate) const DOWNLOAD_PAGE: &str =
    "https://github.com/occupysaas/signxline/releases/tag/desktop-stable";

/// The most characters of a page error that are logged.
const MAX_ERROR_CHARS: usize = 500;
/// The most page errors that are logged per start.
const MAX_ERRORS: u64 = 20;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppInfo {
    version: String,
    platform: Platform,
    updates: UpdateMode,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Platform {
    Linux,
    Macos,
    Windows,
}

/// How this build gets a new version.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(dead_code, reason = "every build is `Off` until the updater is there")]
pub(crate) enum UpdateMode {
    /// The app installs it.
    InPlace,
    /// The app says that there is one and links to the download page.
    Notice,
    /// The app doesn't look for one.
    Off,
}

/// The settings that the page shows. Not the type of the file, so that a change
/// of one doesn't change the other.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageSettings {
    auto_check: bool,
}

type OpenUrl<R> = dyn Fn(&AppHandle<R>, &str) -> bool + Send + Sync;

/// Opens an address in the browser and returns whether that worked. The tests
/// replace it.
pub(crate) struct UrlOpener<R: Runtime>(pub(crate) Box<OpenUrl<R>>);

/// Logs the errors of the page, limited in number and length, so that a page
/// with an endless error doesn't push everything else out of the log.
#[derive(Default)]
pub(crate) struct PageErrors {
    count: AtomicU64,
}

impl PageErrors {
    fn log(&self, text: &str) {
        let before = self.count.fetch_add(1, Ordering::Relaxed);
        if before < MAX_ERRORS {
            tracing::error!("page error: {}", one_line(text));
        } else if before == MAX_ERRORS {
            tracing::warn!("more page errors are not logged");
        }
    }
}

/// The start of the text, without characters that could look like another log
/// line or change a terminal.
fn one_line(text: &str) -> String {
    text.chars()
        .take(MAX_ERROR_CHARS)
        .map(|c| match c {
            '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

/// The start test waits for this line.
#[tauri::command]
pub(crate) fn page_ready() {
    tracing::info!("page ready");
}

#[tauri::command]
pub(crate) fn page_error(errors: State<'_, PageErrors>, text: String) {
    errors.log(&text);
}

#[tauri::command]
pub(crate) fn app_info<R: Runtime>(app: AppHandle<R>) -> AppInfo {
    let platform = if cfg!(windows) {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::Macos
    } else {
        Platform::Linux
    };
    AppInfo {
        // Not CARGO_PKG_VERSION, because the configuration can set another one.
        version: app.package_info().version.to_string(),
        platform,
        updates: UpdateMode::Off,
    }
}

#[tauri::command]
pub(crate) fn get_settings(settings: State<'_, SettingsStore>) -> PageSettings {
    PageSettings {
        auto_check: settings.get().auto_check,
    }
}

/// `async` here means: not on the window's thread, because it waits for the disk.
#[tauri::command(async)]
pub(crate) fn set_auto_check(
    settings: State<'_, SettingsStore>,
    enabled: bool,
) -> Result<(), &'static str> {
    settings
        .update(|settings| settings.auto_check = enabled)
        .map_err(|error| {
            tracing::warn!("the settings can't be saved: {}", error.kind());
            "the settings can't be saved"
        })
}

/// Takes no address, so the page can't choose what is opened.
#[tauri::command(async)]
pub(crate) fn open_download_page<R: Runtime>(
    app: AppHandle<R>,
    opener: State<'_, UrlOpener<R>>,
) -> Result<(), &'static str> {
    if (opener.0)(&app, DOWNLOAD_PAGE) {
        Ok(())
    } else {
        tracing::warn!("the download page can't be opened");
        Err("the download page can't be opened")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log;

    #[test]
    fn page_errors_are_limited() {
        log::testing::install();
        log::testing::take();

        let errors = PageErrors::default();
        for number in 0..50 {
            errors.log(&format!("number {number}\nsecond line"));
        }

        let text = log::testing::take();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 21, "{text}");
        for (number, line) in lines[..20].iter().enumerate() {
            let end = format!("page error: number {number} second line");
            assert!(line.contains(" ERROR ") && line.ends_with(&end), "{line}");
        }
        assert!(lines[20].ends_with("more page errors are not logged"));
    }

    #[test]
    fn page_error_is_one_short_line() {
        assert_eq!(
            one_line("a\nb\r\tc\u{1b}[31m\u{85}\u{2028}\u{2029}d\0"),
            "a b  c [31m   d "
        );
        // Characters of more than one byte aren't split.
        assert_eq!(one_line(&"é".repeat(499)), "é".repeat(499));
        assert_eq!(one_line(&"é".repeat(501)), "é".repeat(500));
        assert_eq!(one_line(""), "");
    }
}
