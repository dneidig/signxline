// The app's commands, one function for each. Only this file imports
// @tauri-apps/api. The Rust side is src-tauri/src/commands.rs.
import { invoke } from "@tauri-apps/api/core";

export interface AppInfo {
  version: string;
  platform: "linux" | "macos" | "windows";
  updates: "inPlace" | "notice" | "off";
}

export interface Settings {
  autoCheck: boolean;
}

export function pageReady(): Promise<void> {
  return invoke("page_ready");
}

export function pageError(text: string): Promise<void> {
  return invoke("page_error", { text });
}

export function appInfo(): Promise<AppInfo> {
  return invoke("app_info");
}

export function getSettings(): Promise<Settings> {
  return invoke("get_settings");
}

export function setAutoCheck(enabled: boolean): Promise<void> {
  return invoke("set_auto_check", { enabled });
}

export function openDownloadPage(): Promise<void> {
  return invoke("open_download_page");
}

// Writes an error to the app's log. Never fails: an error in here would be
// reported too, and so on without end.
export async function logError(error: unknown): Promise<void> {
  try {
    await pageError(describe(error));
  } catch {
    // There is nowhere else to report it.
  }
}

// The name, the message and the first place in the code, as a file name without
// its folder. Of other values only text is used, because an object could hold
// anything.
function describe(error: unknown): string {
  if (error instanceof Error) {
    const place = error.stack?.match(/[^/\\()\s@]+:\d+:\d+/)?.[0];
    return `${error.name}: ${error.message}${place ? ` (${place})` : ""}`;
  }
  return typeof error === "string" ? error : `not an error but: ${typeof error}`;
}
