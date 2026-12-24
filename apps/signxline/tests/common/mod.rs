//! A migrated app on SQLite and disk blobs in a temporary directory.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use signxline::config::{Config, HostsConfig, Mode};
use signxline::{App, Boot, bootstrap};
use signxline_core::{MasterKey, Secret};
use signxline_store::BlobConfig;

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

/// A migrated app whose render pool starts the `signxline` binary: the
/// running executable of a test is the test binary.
pub async fn app(dir: &Path) -> Arc<App> {
    let mut app = bootstrap(config(dir), Boot::Migrate).await.unwrap();
    app.render_exe = Some(PathBuf::from(env!("CARGO_BIN_EXE_signxline")));
    Arc::new(app)
}
