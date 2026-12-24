//! A migrated app on SQLite and disk blobs in a temporary directory.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use signxline::config::{Config, HostsConfig, Mode, RenderConfig};
use signxline::render::pool::{RenderPool, WorkerExe};
use signxline::server::RenderSetup;
use signxline::{App, Boot, ServeRole, bootstrap};
use signxline_api::{ApiConfig, BuildId};
use signxline_core::{MasterKey, Secret};
use signxline_store::BlobConfig;

/// The `signxline` binary: the running executable of a test is the test
/// binary, which is not `signxline`.
pub const EXE: &str = env!("CARGO_BIN_EXE_signxline");

/// The build the tests' apps and render setups use, so that no test hashes
/// a test binary.
pub const TEST_BUILD: &str = "test-build-1";

/// A configuration that `serve` accepts: `dev` mode, both listeners on
/// loopback with a port the system picks, and the dev hosts.
pub fn config(dir: &Path) -> Config {
    let mut c = Config::default();
    c.server.mode = Mode::Dev;
    c.server.listen = ([127, 0, 0, 1], 0).into();
    c.server.metrics_listen = ([127, 0, 0, 1], 0).into();
    let dev_hosts = vec!["localhost".to_owned(), "127.0.0.1".to_owned()];
    c.hosts = HostsConfig {
        oauth: dev_hosts.clone(),
        rest: dev_hosts,
    };
    c.store.url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    c.blobs = BlobConfig::Disk {
        path: dir.join("blobs"),
    };
    c.crypto.master_key = Some(Secret(MasterKey::generate().to_base64()));
    // Outside Linux the render worker's memory limit is not enforced, and
    // `serve` refuses to start unless this says so on purpose (Plan 1.4b
    // spec §10.5). On Linux the test configs leave it unset.
    if cfg!(not(target_os = "linux")) {
        c.render.allow_unenforced_memory_limit = true;
    }
    c
}

/// Makes `app`'s render pool start the `signxline` binary, and gives it the
/// build [`TEST_BUILD`]. Call it before the `App` goes into its `Arc`.
pub fn set_render_for_tests(app: &mut App) {
    app.render_exe = Some(PathBuf::from(EXE));
    app.build = Some(BuildId::new(TEST_BUILD));
}

/// A migrated app whose render pool starts the `signxline` binary, with the
/// build [`TEST_BUILD`] ([`set_render_for_tests`]).
pub async fn app(dir: &Path) -> Arc<App> {
    let mut app = bootstrap(config(dir), Boot::Migrate).await.unwrap();
    set_render_for_tests(&mut app);
    Arc::new(app)
}

/// A render setup whose pool starts the `signxline` binary with the slots
/// of every role, under the default `render` and `api` limits, and the
/// build [`TEST_BUILD`]. Call it inside a Tokio runtime.
pub fn render_setup() -> RenderSetup {
    RenderSetup {
        pool: RenderPool::new(
            &RenderConfig::default(),
            WorkerExe::given(EXE),
            ApiConfig::default().document_max_bytes,
            ServeRole::All,
        ),
        build: BuildId::new(TEST_BUILD),
    }
}
