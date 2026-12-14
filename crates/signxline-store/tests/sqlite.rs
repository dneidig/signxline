//! Runs the shared store suite against the SQLite driver.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use signxline_store::{
    Driver, NewJob, SCHEMA_VERSION, SqliteStore, Store, StoreError, store_from_url, storetest,
};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

/// Opens `path` directly with sqlx, without the store.
async fn raw_pool(path: &Path, create: bool) -> SqlitePool {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(create);
    SqlitePoolOptions::new()
        .connect_with(options)
        .await
        .expect("open SQLite file with sqlx")
}

/// Creates the file at `path` and runs `sql` in it.
async fn prepare(path: &Path, sql: &'static str) {
    let pool = raw_pool(path, true).await;
    sqlx::raw_sql(sql)
        .execute(&pool)
        .await
        .expect("prepare file");
    pool.close().await;
}

/// Whether the file at `path` has a table of this name.
async fn has_table(path: &Path, name: &str) -> bool {
    let pool = raw_pool(path, false).await;
    let found = sqlx::query("SELECT 1 FROM sqlite_master WHERE type = ? AND name = ?")
        .bind("table")
        .bind(name.to_owned())
        .fetch_optional(&pool)
        .await
        .expect("read sqlite_master")
        .is_some();
    pool.close().await;
    found
}

async fn open_store(path: &Path) -> SqliteStore {
    let url = format!("sqlite://{}", path.display());
    SqliteStore::open(&url).await.expect("open SQLite store")
}

#[tokio::test]
async fn migrate_refuses_a_foreign_database() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("foreign.sqlite");
    prepare(&path, "CREATE TABLE other (x INTEGER);").await;

    let store = open_store(&path).await;
    assert!(
        matches!(store.migrate().await, Err(StoreError::Db(_))),
        "a database with foreign tables and no schema_meta must be refused"
    );
    assert!(
        !has_table(&path, "schema_meta").await,
        "nothing was created"
    );
    assert!(
        has_table(&path, "other").await,
        "the foreign table is untouched"
    );
}

#[tokio::test]
async fn migrate_refuses_schema_meta_without_a_row() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("no-row.sqlite");
    prepare(
        &path,
        "CREATE TABLE schema_meta (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL);",
    )
    .await;

    let store = open_store(&path).await;
    assert!(
        matches!(store.migrate().await, Err(StoreError::Db(_))),
        "schema_meta without its row must be refused"
    );
}

#[tokio::test]
async fn migrate_upgrades_schema_1() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("schema-1.sqlite");
    prepare(
        &path,
        include_str!("../migrations/sqlite/0001_foundation.sql"),
    )
    .await;
    prepare(
        &path,
        "INSERT INTO schema_meta (id, version) VALUES (1, 1);",
    )
    .await;

    let store = open_store(&path).await;
    store.migrate().await.expect("migrate from schema 1");
    store.init_instance("abcdef0123456789").await.expect("init");
    assert_eq!(
        store
            .instance()
            .await
            .expect("instance")
            .map(|i| i.schema_version),
        Some(SCHEMA_VERSION)
    );
    let mut tx = store.begin().await.expect("begin");
    let id = tx
        .enqueue_job(NewJob::new("mail", serde_json::json!({})))
        .await
        .expect("enqueue on the upgraded schema");
    tx.commit().await.expect("commit");
    assert!(store.get_job(id).await.expect("get job").is_some());
}

// Several worker threads, so that the concurrent cases really race.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sqlite_passes_storetest() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let next = AtomicUsize::new(0);

    storetest::run_all(|| {
        let n = next.fetch_add(1, Ordering::Relaxed);
        let path = dir.path().join(format!("store-{n}.sqlite"));
        async move { Arc::new(open_store(&path).await) as Arc<dyn Store> }
    })
    .await;
}

#[tokio::test]
async fn store_from_url_opens_sqlite() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("from-url.sqlite");
    let url = format!("sqlite://{}", path.display());
    let store = store_from_url(&url)
        .await
        .expect("open SQLite store by URL");
    assert_eq!(store.driver(), Driver::Sqlite);
}

#[tokio::test]
async fn store_from_url_refuses_other_schemes() {
    let got = store_from_url("mysql://user:pw-marker@host/db").await;
    assert!(
        matches!(
            &got,
            Err(StoreError::Db(text)) if text == "unsupported database URL scheme"
        ),
        "an unknown scheme must be refused without echoing the URL"
    );
}
