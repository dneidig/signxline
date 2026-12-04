//! What the page may do. The files are read as they are, and the commands are
//! called through Tauri's own permission check, with the mock runtime and the
//! app's real configuration.
//!
//! Only debug builds of Tauri name the missing permission in a refusal, so these
//! tests don't pass with `--release`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, CapabilityBuilder, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder};
use tauri::utils::config::{AppDirectoriesOverride, AppDirectoryOverrides};
use tauri::webview::InvokeRequest;
use tauri::{App, Context, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tempfile::TempDir;

const OWN_ADDRESS: &str = if cfg!(windows) {
    "http://tauri.localhost"
} else {
    "tauri://localhost"
};

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

fn read_json(path: &str) -> Value {
    serde_json::from_str(&read(path)).unwrap()
}

/// The items of the one list in `source` that begins with `start`, sorted. Each
/// must have the given text around it, so nothing is overlooked.
fn list(source: &str, start: &str, before: &str, after: &str) -> Vec<String> {
    let parts: Vec<&str> = source.split(start).collect();
    assert_eq!(parts.len(), 2, "{start} must be there once");
    let (items, _) = parts[1].split_once(']').unwrap();
    let mut items: Vec<String> = items
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| {
            item.strip_prefix(before)
                .and_then(|item| item.strip_suffix(after))
                .unwrap_or_else(|| panic!("unexpected item: {item}"))
                .to_owned()
        })
        .collect();
    items.sort();
    items
}

/// The commands in `build.rs`.
fn commands() -> Vec<String> {
    let commands = list(&read("build.rs"), "COMMANDS: &[&str] = &[", "\"", "\"");
    assert!(!commands.is_empty());
    commands
}

fn permission(command: &str) -> String {
    format!("allow-{}", command.replace('_', "-"))
}

#[test]
fn capability_is_exactly_the_commands() {
    let commands = commands();
    let registered = list(&read("src/lib.rs"), "generate_handler![", "commands::", "");
    assert_eq!(registered, commands);

    let mut capability = read_json("capabilities/main.json");
    let fields = capability.as_object_mut().unwrap();
    fields.remove("$schema");
    fields.remove("description");
    // Every other field is compared, so there is no remote address either.
    let permissions: Vec<String> = commands.iter().map(|name| permission(name)).collect();
    let expected = json!({
        "identifier": "main",
        "local": true,
        "windows": ["main"],
        "permissions": permissions,
    });
    assert_eq!(capability, expected);
}

#[test]
fn there_is_one_capability_file() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
    let names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["main.json"]);
}

#[test]
fn policy_is_strict() {
    let config = read_json("tauri.conf.json");
    let app = config["app"].as_object().unwrap();
    // A window in the configuration would have no navigation handler.
    assert_eq!(app["windows"], json!([]));
    assert!(matches!(
        app.get("withGlobalTauri"),
        None | Some(Value::Bool(false))
    ));

    // No other field: not a second policy for development, no capabilities
    // beside the file, and none of the options that loosen the policy.
    let security = app["security"].as_object().unwrap();
    let mut fields: Vec<&String> = security.keys().collect();
    fields.sort();
    assert_eq!(fields, ["csp", "freezePrototype"]);
    assert_eq!(security["freezePrototype"], json!(true));

    let mut directives: Vec<(&str, Vec<&str>)> = security["csp"]
        .as_str()
        .unwrap()
        .split(';')
        .map(|directive| {
            let mut words = directive.split_whitespace();
            (words.next().unwrap(), words.collect())
        })
        .collect();
    directives.sort();
    let expected = [
        ("base-uri", vec!["'none'"]),
        // Tauri's own addresses for messages.
        ("connect-src", vec!["ipc:", "http://ipc.localhost"]),
        ("default-src", vec!["'self'"]),
        ("form-action", vec!["'none'"]),
        ("object-src", vec!["'none'"]),
    ];
    assert_eq!(directives, expected);
}

/// The log of all apps in this process, because only the first can set it. The
/// folder is below `target`, and what an earlier run left there is removed.
static LOGS: LazyLock<PathBuf> = LazyLock::new(|| {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("security-logs");
    if dir.exists() {
        fs::remove_dir_all(&dir).unwrap();
    }
    dir
});

struct TestApp {
    app: App<MockRuntime>,
    /// The addresses that would have been opened in the browser.
    opened: Arc<Mutex<Vec<String>>>,
    config_dir: PathBuf,
    _dir: TempDir,
}

impl TestApp {
    /// The app as `run` starts it, but with the mock runtime, its own folders,
    /// another version and no browser.
    #[expect(
        deprecated,
        reason = "`run_iteration` is the way to run the setup hook without waiting for the end"
    )]
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config_dir = dir.path().join("config");

        let mut context: Context<MockRuntime> = tauri::generate_context!(test = true);
        context.package_info_mut().version = "9.8.7".parse().unwrap();
        // All of them, so that nothing is written to the developer's folders.
        context.config_mut().app.app_directories_override =
            Some(AppDirectoriesOverride::Directories(AppDirectoryOverrides {
                config: Some(config_dir.clone()),
                data: Some(dir.path().join("data")),
                local_data: Some(dir.path().join("local-data")),
                cache: Some(dir.path().join("cache")),
                log: Some(LOGS.clone()),
            }));

        let opened = Arc::new(Mutex::new(Vec::new()));
        let recorder = opened.clone();
        let builder = signxline_desktop_lib::configure(mock_builder(), move |_, url| {
            recorder.lock().unwrap().push(url.to_owned());
            true
        });

        // One after the other, so that nothing is logged while the first app
        // sets the log.
        static STARTING: Mutex<()> = Mutex::new(());
        let guard = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let mut app = builder.build(context).unwrap();
        app.run_iteration(|_, _| {});
        drop(guard);

        Self {
            app,
            opened,
            config_dir,
            _dir: dir,
        }
    }

    fn window(&self) -> WebviewWindow<MockRuntime> {
        self.app.get_webview_window("main").unwrap()
    }

    /// Calls a command from the app's window.
    fn call(&self, command: &str, args: Value) -> Result<Value, String> {
        call(&self.window(), OWN_ADDRESS, command, args)
    }
}

/// Calls a command the way a page with this address does.
fn call(
    window: &WebviewWindow<MockRuntime>,
    address: &str,
    command: &str,
    args: Value,
) -> Result<Value, String> {
    let request = InvokeRequest {
        cmd: command.to_owned(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: address.parse().unwrap(),
        body: InvokeBody::Json(args),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_owned(),
    };
    get_ipc_response(window, request)
        .map(|body| body.deserialize().unwrap())
        .map_err(|error| error.as_str().unwrap().to_owned())
}

fn args(command: &str) -> Value {
    match command {
        "page_error" => json!({ "text": "from a test" }),
        "set_auto_check" => json!({ "enabled": true }),
        _ => json!({}),
    }
}

#[test]
fn every_listed_command_is_allowed() {
    let app = TestApp::start();
    assert_eq!(app.app.webview_windows().len(), 1);
    for command in commands() {
        if let Err(error) = app.call(&command, args(&command)) {
            panic!("{command}: {error}");
        }
    }
}

#[test]
fn commands_answer() {
    let app = TestApp::start();
    let info = json!({
        "version": "9.8.7",
        "platform": std::env::consts::OS,
        "updates": "off",
    });
    assert_eq!(app.call("app_info", json!({})), Ok(info));

    let get = || app.call("get_settings", json!({})).unwrap();
    assert_eq!(get(), json!({ "autoCheck": true }));
    let result = app.call("set_auto_check", json!({ "enabled": false }));
    assert_eq!(result, Ok(Value::Null));
    assert_eq!(get(), json!({ "autoCheck": false }));
    // It is saved, and in the test's own folder.
    let file = fs::read_to_string(app.config_dir.join("settings.json")).unwrap();
    assert!(file.contains(r#""auto_check": false"#), "{file}");
}

#[test]
fn failed_save_is_an_error() {
    let app = TestApp::start();
    // A file where the folder should be.
    fs::write(&app.config_dir, "").unwrap();
    let result = app.call("set_auto_check", json!({ "enabled": false }));
    assert_eq!(result, Err("the settings can't be saved".to_owned()));
    let settings = app.call("get_settings", json!({})).unwrap();
    assert_eq!(settings, json!({ "autoCheck": true }));
}

#[test]
fn download_page_is_fixed() {
    let app = TestApp::start();
    // An address from the page is ignored.
    let args = json!({ "url": "https://example.com" });
    assert_eq!(app.call("open_download_page", args), Ok(Value::Null));
    assert_eq!(
        *app.opened.lock().unwrap(),
        ["https://github.com/occupysaas/signxline/releases/tag/desktop-stable"]
    );
}

#[test]
fn page_messages_are_logged() {
    let app = TestApp::start();
    app.call("page_ready", json!({})).unwrap();
    let text = json!({ "text": "logged by a test\nin one line" });
    app.call("page_error", text).unwrap();

    let log = fs::read_to_string(LOGS.join("signxline.log")).unwrap();
    let has = |level: &str, end: &str| {
        log.lines()
            .any(|line| line.contains(level) && line.ends_with(end))
    };
    assert!(has(" INFO ", "signxline 9.8.7 started"), "{log}");
    assert!(has(" INFO ", "page ready"), "{log}");
    let error = "page error: logged by a test in one line";
    assert!(has(" ERROR ", error), "{log}");
}

#[test]
fn other_window_is_refused() {
    let app = TestApp::start();
    let other = WebviewWindowBuilder::new(&app.app, "other", WebviewUrl::default())
        .build()
        .unwrap();
    for command in commands() {
        let error = call(&other, OWN_ADDRESS, &command, args(&command)).unwrap_err();
        let start = format!("{command} not allowed on window \"other\"");
        assert!(error.starts_with(&start), "{error}");
        let end = format!("permission: {}", permission(&command));
        assert!(error.ends_with(&end), "{error}");

        // The same call works in the app's window.
        app.call(&command, args(&command)).unwrap();
    }
}

#[test]
fn other_address_is_refused() {
    let app = TestApp::start();
    let window = app.window();
    for command in commands() {
        let address = "https://example.com/";
        let error = call(&window, address, &command, args(&command)).unwrap_err();
        let start = format!("{command} not allowed on window \"main\"");
        assert!(error.starts_with(&start), "{error}");
        assert!(error.contains("URL: https://example.com/"), "{error}");
        let end = format!("permission: {}", permission(&command));
        assert!(error.ends_with(&end), "{error}");

        // The same call works from the app's own address.
        app.call(&command, args(&command)).unwrap();
    }
}

#[test]
fn plugin_commands_are_refused() {
    let app = TestApp::start();
    for (command, name, permission) in [
        (
            "plugin:opener|open_url",
            "opener.open_url",
            "opener:allow-open-url",
        ),
        (
            "plugin:event|listen",
            "event.listen",
            "core:event:allow-listen",
        ),
    ] {
        // Without arguments, so that nothing happens when the call is allowed.
        let error = app.call(command, json!({})).unwrap_err();
        let start = format!("{name} not allowed. Permissions associated with this command: ");
        assert!(error.starts_with(&start), "{error}");
        assert!(error.contains(permission), "{error}");

        // With the permission, the same call gets as far as its arguments. So
        // the command is there, and only the permission was missing.
        let capability = CapabilityBuilder::new(format!("test-{name}"))
            .window("main")
            .permission(permission);
        app.app.add_capability(capability).unwrap();
        let error = app.call(command, json!({})).unwrap_err();
        assert!(error.starts_with("invalid args"), "{error}");
    }

    // The app has no updater yet, so there is no permission to name.
    let error = app.call("plugin:updater|check", json!({})).unwrap_err();
    assert_eq!(error, "updater.check not allowed. Plugin not found");
}
