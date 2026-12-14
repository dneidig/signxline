//! Runs the shared store suite and the driver's own cases against
//! PostgreSQL. The server comes from `SIGNXLINE_TEST_PG_URL`; without it
//! every test prints that it was skipped and returns.
//!
//! Each store gets a schema of its own, dropped when the test ends. A test
//! that panics leaves its schemas behind; the server that `make test-pg`
//! starts is thrown away afterwards, so nothing is cleaned up by hand.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use signxline_core::{AccountId, UserId, WrappedKey};
use signxline_store::{
    Account, Driver, Membership, NewJob, PgStore, Role, SCHEMA_VERSION, Store, StoreError, User,
    UserStatus, store_from_url, storetest,
};
use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::{AssertSqlSafe, Row};
use time::OffsetDateTime;

/// The server's URL, or `None` (after saying so) when it is not set.
fn base_url() -> Option<String> {
    match std::env::var("SIGNXLINE_TEST_PG_URL") {
        Ok(url) if !url.is_empty() => Some(url),
        _ => {
            println!("skipped: SIGNXLINE_TEST_PG_URL unset");
            None
        }
    }
}

/// A pool of one connection on the base URL, for setting up and checking.
async fn admin_pool(base: &str) -> PgPool {
    PgPoolOptions::new()
        .max_connections(1)
        .connect(base)
        .await
        .expect("connect to the test server")
}

/// Runs one statement on the base URL.
async fn admin_exec(base: &str, sql: String) {
    let pool = admin_pool(base).await;
    sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(&pool)
        .await
        .expect("admin statement");
    pool.close().await;
}

/// Creates a new, empty schema and returns its name and a URL whose
/// connections use it as their current schema.
async fn fresh_schema(base: &str) -> (String, String) {
    let name = format!("t_{}", AccountId::new().to_string().replace('-', ""));
    admin_exec(base, format!("CREATE SCHEMA {name}")).await;
    let separator = if base.contains('?') { '&' } else { '?' };
    let url = format!("{base}{separator}options=-c%20search_path%3D{name}");
    (name, url)
}

/// Drops the schemas and everything in them.
async fn drop_schemas(base: &str, names: &[String]) {
    for name in names {
        admin_exec(base, format!("DROP SCHEMA {name} CASCADE")).await;
    }
}

/// Runs `sql` in the schema behind `url`.
async fn prepare(url: &str, sql: &'static str) {
    let pool = admin_pool(url).await;
    sqlx::raw_sql(sql)
        .execute(&pool)
        .await
        .expect("prepare schema");
    pool.close().await;
}

/// Whether `schema` has a table of this name.
async fn has_table(base: &str, schema: &str, table: &str) -> bool {
    let pool = admin_pool(base).await;
    let found =
        sqlx::query("SELECT 1 FROM pg_catalog.pg_tables WHERE schemaname = $1 AND tablename = $2")
            .bind(schema.to_owned())
            .bind(table.to_owned())
            .fetch_optional(&pool)
            .await
            .expect("read pg_tables")
            .is_some();
    pool.close().await;
    found
}

async fn open_store(url: &str) -> PgStore {
    PgStore::open(url).await.expect("open PostgreSQL store")
}

fn user(email: &str) -> User {
    User {
        id: UserId::new(),
        email: email.to_owned(),
        name: "Test User".to_owned(),
        password_hash: None,
        status: UserStatus::Active,
        created_at: OffsetDateTime::UNIX_EPOCH,
    }
}

/// An account with plain data shaped like a wrapped key; no real key
/// material.
fn account(name: &str) -> Account {
    Account {
        id: AccountId::new(),
        name: name.to_owned(),
        wrapped_key: WrappedKey {
            kek_id: "00112233aabbccdd".to_owned(),
            nonce: [1; 12],
            ciphertext: vec![1; 48],
        },
        settings: serde_json::json!({}),
        created_at: OffsetDateTime::UNIX_EPOCH,
    }
}

// Several worker threads, so that the concurrent cases really race.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_passes_storetest() {
    let Some(base) = base_url() else { return };
    let schemas = Mutex::new(Vec::new());

    storetest::run_all(|| {
        let base = base.clone();
        let schemas = &schemas;
        async move {
            let (name, url) = fresh_schema(&base).await;
            schemas.lock().expect("schema list").push(name);
            Arc::new(open_store(&url).await) as Arc<dyn Store>
        }
    })
    .await;

    let names = schemas.into_inner().expect("schema list");
    drop_schemas(&base, &names).await;
}

#[tokio::test]
async fn migrate_refuses_a_foreign_database() {
    let Some(base) = base_url() else { return };
    let (name, url) = fresh_schema(&base).await;
    prepare(&url, "CREATE TABLE other (x INTEGER);").await;

    let store = open_store(&url).await;
    assert!(
        matches!(store.migrate().await, Err(StoreError::Db(_))),
        "a schema with foreign tables and no schema_meta must be refused"
    );
    assert!(
        !has_table(&base, &name, "schema_meta").await,
        "nothing was created"
    );
    assert!(
        has_table(&base, &name, "other").await,
        "the foreign table is untouched"
    );
    drop_schemas(&base, &[name]).await;
}

#[tokio::test]
async fn migrate_upgrades_schema_1() {
    let Some(base) = base_url() else { return };
    let (name, url) = fresh_schema(&base).await;
    prepare(
        &url,
        include_str!("../migrations/postgres/0001_foundation.sql"),
    )
    .await;
    prepare(&url, "INSERT INTO schema_meta (id, version) VALUES (1, 1);").await;

    let store = open_store(&url).await;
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
    drop_schemas(&base, &[name]).await;
}

#[tokio::test]
async fn migrate_refuses_a_schema_with_only_a_view() {
    let Some(base) = base_url() else { return };
    let (name, url) = fresh_schema(&base).await;
    prepare(&url, "CREATE VIEW other_view AS SELECT 1 AS x;").await;

    let store = open_store(&url).await;
    assert!(
        matches!(store.migrate().await, Err(StoreError::Db(_))),
        "a schema with a foreign view and no schema_meta must be refused"
    );
    assert!(
        !has_table(&base, &name, "schema_meta").await,
        "nothing was created"
    );
    drop_schemas(&base, &[name]).await;
}

#[tokio::test]
async fn migrate_refuses_schema_meta_without_a_row() {
    let Some(base) = base_url() else { return };
    let (name, url) = fresh_schema(&base).await;
    prepare(
        &url,
        "CREATE TABLE schema_meta (id INTEGER PRIMARY KEY CHECK (id = 1), version BIGINT NOT NULL);",
    )
    .await;

    let store = open_store(&url).await;
    assert!(
        matches!(store.migrate().await, Err(StoreError::Db(_))),
        "schema_meta without its row must be refused"
    );
    drop_schemas(&base, &[name]).await;
}

#[tokio::test]
async fn concurrent_migrations_all_succeed() {
    let Some(base) = base_url() else { return };
    let (name, url) = fresh_schema(&base).await;
    let a = open_store(&url).await;
    let b = open_store(&url).await;
    let c = open_store(&url).await;
    let d = open_store(&url).await;

    let results = tokio::join!(a.migrate(), b.migrate(), c.migrate(), d.migrate());
    assert_eq!(results, (Ok(()), Ok(()), Ok(()), Ok(())));
    assert_eq!(a.instance().await, Ok(None));
    drop_schemas(&base, &[name]).await;
}

#[tokio::test]
async fn foreign_key_error_names_only_code_and_constraint() {
    let Some(base) = base_url() else { return };
    let (name, url) = fresh_schema(&base).await;
    let store = open_store(&url).await;
    store.migrate().await.expect("migrate");

    // The user exists and the account does not, so only one constraint can
    // refuse the row.
    let member = user("dora@example.com");
    let mut tx = store.begin().await.expect("begin");
    tx.upsert_user(&member).await.expect("upsert user");
    tx.commit().await.expect("commit");

    let membership = Membership {
        user_id: member.id,
        account_id: AccountId::new(),
        is_default: false,
        role: Role::Sender,
    };
    let mut tx = store.begin().await.expect("begin");
    assert_eq!(
        tx.upsert_membership(&membership).await,
        Err(StoreError::Db(
            "PostgreSQL error 23503 on constraint membership_account_id_fkey".to_owned()
        ))
    );
    tx.rollback().await.expect("rollback");
    drop_schemas(&base, &[name]).await;
}

#[tokio::test]
async fn concurrent_default_changes_both_succeed() {
    let Some(base) = base_url() else { return };
    let (name, url) = fresh_schema(&base).await;
    let store = Arc::new(open_store(&url).await);
    store.migrate().await.expect("migrate");

    let member = user("carol@example.com");
    let first = account("First");
    let second = account("Second");
    let mut tx = store.begin().await.expect("begin");
    tx.upsert_user(&member).await.expect("upsert user");
    tx.upsert_account(&first).await.expect("upsert account");
    tx.upsert_account(&second).await.expect("upsert account");
    tx.commit().await.expect("commit");

    // The first transaction sets its default and stays open.
    let first_default = Membership {
        user_id: member.id,
        account_id: first.id,
        is_default: true,
        role: Role::Admin,
    };
    let mut one = store.begin().await.expect("begin");
    one.upsert_membership(&first_default)
        .await
        .expect("first default");

    // The second waits for the first, then replaces its default.
    let second_default = Membership {
        account_id: second.id,
        ..first_default.clone()
    };
    let other = Arc::clone(&store);
    let wanted = second_default.clone();
    let waiting = tokio::spawn(async move {
        let mut two = other.begin().await.expect("begin");
        let done = two.upsert_membership(&wanted).await;
        if done.is_ok() {
            two.commit().await.expect("commit");
        }
        done
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !waiting.is_finished(),
        "the second change waits for the first"
    );
    one.commit().await.expect("commit");
    assert_eq!(waiting.await.expect("second task"), Ok(()));

    let mut tx = store.begin().await.expect("begin");
    let got = tx.memberships_for_user(member.id).await.expect("list");
    tx.rollback().await.expect("rollback");
    assert_eq!(
        got,
        vec![
            second_default,
            Membership {
                is_default: false,
                ..first_default
            }
        ]
    );
    drop_schemas(&base, &[name]).await;
}

#[tokio::test]
async fn concurrent_dedupe_returns_the_first_job() {
    let Some(base) = base_url() else { return };
    let (name, url) = fresh_schema(&base).await;
    // The store's connections carry the schema's name, so that the lock
    // check below sees only this test's sessions, also on a shared server.
    let url = format!("{url}&application_name={name}");
    let store = Arc::new(open_store(&url).await);
    store.migrate().await.expect("migrate");
    let keyed = || NewJob {
        dedupe_key: Some("account-1".to_owned()),
        ..NewJob::new("sync", serde_json::json!({}))
    };

    // The first transaction enqueues and stays open.
    let mut one = store.begin().await.expect("begin");
    let first = one.enqueue_job(keyed()).await.expect("first enqueue");

    // The second waits for it, then finds its job.
    let other = Arc::clone(&store);
    let waiting = tokio::spawn(async move {
        let mut two = other.begin().await.expect("begin");
        let got = two.enqueue_job(keyed()).await;
        two.commit().await.expect("commit");
        got
    });
    // Wait until the second insert is blocked on the first one's row, so
    // that the test covers the wait and not a plain conflict after commit.
    let watcher = admin_pool(&base).await;
    let mut blocked = false;
    for _ in 0..100 {
        let row = sqlx::query(
            "SELECT count(*) AS n FROM pg_catalog.pg_stat_activity \
             WHERE wait_event_type = 'Lock' AND application_name = $1 \
             AND query LIKE 'INSERT INTO job %'",
        )
        .bind(name.clone())
        .fetch_one(&watcher)
        .await
        .expect("read pg_stat_activity");
        if row.get::<i64, _>("n") > 0 {
            blocked = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    watcher.close().await;
    assert!(blocked, "the second enqueue waits for the first");
    assert!(!waiting.is_finished());
    one.commit().await.expect("commit");
    assert_eq!(waiting.await.expect("second task"), Ok(first));
    let claimed = store
        .claim_jobs("w1", &["sync"], 10, Duration::from_secs(60))
        .await
        .expect("claim");
    assert_eq!(claimed.len(), 1);
    drop_schemas(&base, &[name]).await;
}

#[tokio::test]
async fn store_from_url_opens_postgres() {
    let Some(base) = base_url() else { return };
    let (name, url) = fresh_schema(&base).await;

    let store = store_from_url(&url).await.expect("open by the given URL");
    assert_eq!(store.driver(), Driver::Postgres);
    drop(store);

    // Both spellings of the scheme, whichever the base URL uses.
    let long = match url.strip_prefix("postgres:") {
        Some(rest) => format!("postgresql:{rest}"),
        None => url.clone(),
    };
    let store = store_from_url(&long)
        .await
        .expect("open by postgresql: URL");
    assert_eq!(store.driver(), Driver::Postgres);
    drop(store);

    let short = match url.strip_prefix("postgresql:") {
        Some(rest) => format!("postgres:{rest}"),
        None => url,
    };
    let store = store_from_url(&short).await.expect("open by postgres: URL");
    assert_eq!(store.driver(), Driver::Postgres);
    drop(store);

    drop_schemas(&base, &[name]).await;
}

/// The server's URL when it also serves TLS (`make test-pg` starts it so
/// and sets `SIGNXLINE_TEST_PG_TLS=1`), or `None` after saying so.
fn tls_base_url() -> Option<String> {
    let base = base_url()?;
    if std::env::var("SIGNXLINE_TEST_PG_TLS").as_deref() == Ok("1") {
        Some(base)
    } else {
        println!("skipped: SIGNXLINE_TEST_PG_TLS unset");
        None
    }
}

#[tokio::test]
async fn sslmode_require_connects_over_tls() {
    let Some(base) = tls_base_url() else { return };
    let (name, url) = fresh_schema(&base).await;
    let url = format!("{url}&sslmode=require");

    let store = PgStore::open(&url)
        .await
        .expect("open with sslmode=require");
    store.migrate().await.expect("migrate over TLS");
    drop(store);

    let pool = admin_pool(&url).await;
    let ssl: bool = sqlx::query("SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()")
        .fetch_one(&pool)
        .await
        .expect("read pg_stat_ssl")
        .get("ssl");
    pool.close().await;
    assert!(ssl, "the connection must use TLS");

    drop_schemas(&base, &[name]).await;
}

#[tokio::test]
async fn verifying_sslmodes_refuse_an_untrusted_certificate() {
    let Some(base) = tls_base_url() else { return };
    let separator = if base.contains('?') { '&' } else { '?' };
    let with_mode = |mode: &str| format!("{base}{separator}sslmode={mode}");

    // Control: the same server and credentials open without a check.
    let store = PgStore::open(&with_mode("require"))
        .await
        .expect("open with sslmode=require");
    drop(store);

    // The test server's certificate is self-signed, so no trust store holds
    // it. verify-ca forgives a wrong host name, so its refusal comes from
    // the trust check alone; rustls reports it as invalid data.
    for mode in ["verify-ca", "verify-full"] {
        assert_eq!(
            PgStore::open(&with_mode(mode)).await.err(),
            Some(StoreError::Db("I/O error: invalid data".to_owned())),
            "sslmode={mode}"
        );
    }
}
