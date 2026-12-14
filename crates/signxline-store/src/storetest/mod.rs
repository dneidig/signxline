//! The shared test suite that every driver must pass.
//!
//! A driver's integration test calls [`run_all`] with a factory that opens
//! a fresh, empty store on each call.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use signxline_core::{AccountId, BlobId, JobId, Secret, UserId, WrappedKey};
use time::{OffsetDateTime, UtcOffset};

use crate::jobs::LEASE_EXPIRED_ERROR;
use crate::{
    Account, BlobMeta, Driver, InstanceInfo, JobStatus, Membership, NewJob, Role, SCHEMA_VERSION,
    Store, StoreError, User, UserStatus,
};

/// Runs every case, each on a fresh store from `make` that has been migrated
/// once. Panics on the first failure; the case name is printed before each
/// case runs.
pub async fn run_all<F, Fut>(make: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = Arc<dyn Store>>,
{
    macro_rules! case {
        ($name:ident) => {{
            let name = stringify!($name);
            eprintln!("storetest case: {name}");
            let store = make().await;
            store
                .migrate()
                .await
                .unwrap_or_else(|e| panic!("storetest {name}: first migrate failed: {e}"));
            $name(store).await;
        }};
    }

    case!(account_roundtrip);
    case!(user_email_lookup_case_insensitive);
    case!(duplicate_email_conflicts);
    case!(one_default_membership_per_user);
    case!(memberships_ordered_default_first);
    case!(blob_meta_scoped_to_account);
    case!(rollback_discards);
    case!(migrate_is_idempotent);
    case!(refuses_newer_schema);
    case!(init_instance_once);
    case!(timestamps_before_2000_truncate_toward_earlier);
    case!(enqueue_in_tx_visible_after_commit);
    case!(rolled_back_job_never_runs);
    case!(claim_respects_run_at_and_kind);
    case!(expired_lease_reclaimed);
    case!(heartbeat_after_reclaim_is_lease_lost);
    case!(fail_backoff_schedule);
    case!(permanent_failure_stops);
    case!(max_attempts_marks_failed);
    case!(dedupe_key_collapses);
    case!(concurrent_claims_are_disjoint);
    case!(concurrent_reclaims_are_disjoint);
    case!(invalid_jobs_and_leases_refused);
}

/// Test hook: overwrites the schema version recorded in the database.
pub async fn force_schema_version(store: &dyn Store, version: i64) -> Result<(), StoreError> {
    store.force_schema_version(version).await
}

// ---- fixtures ----

/// A timestamp in whole microseconds (PostgreSQL keeps microseconds).
fn ts(micros_since_epoch: i128) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(micros_since_epoch * 1_000).expect("timestamp")
}

/// Plain data shaped like a wrapped key; no real key material.
fn wrapped(tag: u8) -> WrappedKey {
    WrappedKey {
        kek_id: "00112233aabbccdd".to_owned(),
        nonce: [tag; 12],
        ciphertext: vec![tag; 48],
    }
}

fn account(name: &str) -> Account {
    Account {
        id: AccountId::new(),
        name: name.to_owned(),
        wrapped_key: wrapped(1),
        settings: serde_json::json!({ "locale": "en", "limits": { "envelopes": 10 } }),
        created_at: ts(1_765_000_000_123_456),
    }
}

fn user(email: &str, password: Option<&str>) -> User {
    User {
        id: UserId::new(),
        email: email.to_owned(),
        name: "Test User".to_owned(),
        password_hash: password.map(|p| Secret(p.to_owned())),
        status: UserStatus::Active,
        created_at: ts(1_765_000_100_000_001),
    }
}

fn assert_user_eq(got: &User, want: &User) {
    assert_eq!(got.id, want.id, "user id");
    assert_eq!(got.email, want.email, "user email");
    assert_eq!(got.name, want.name, "user name");
    assert_eq!(
        got.password_hash.as_ref().map(Secret::expose),
        want.password_hash.as_ref().map(Secret::expose),
        "user password hash"
    );
    assert_eq!(got.status, want.status, "user status");
    assert_eq!(got.created_at, want.created_at, "user created_at");
}

async fn put_account(store: &dyn Store, a: &Account) {
    let mut tx = store.begin().await.expect("begin");
    tx.upsert_account(a).await.expect("upsert account");
    tx.commit().await.expect("commit");
}

async fn put_user(store: &dyn Store, u: &User) {
    let mut tx = store.begin().await.expect("begin");
    tx.upsert_user(u).await.expect("upsert user");
    tx.commit().await.expect("commit");
}

async fn get_account(store: &dyn Store, id: AccountId) -> Option<Account> {
    let mut tx = store.begin().await.expect("begin");
    let a = tx.get_account(id).await.expect("get account");
    tx.rollback().await.expect("rollback");
    a
}

async fn memberships(store: &dyn Store, user: UserId) -> Vec<Membership> {
    let mut tx = store.begin().await.expect("begin");
    let m = tx.memberships_for_user(user).await.expect("memberships");
    tx.rollback().await.expect("rollback");
    m
}

// ---- cases ----

async fn account_roundtrip(store: Arc<dyn Store>) {
    let store = &*store;
    let mut a = account("Acme");
    // A non-UTC offset must come back as the same instant.
    a.created_at = a
        .created_at
        .to_offset(UtcOffset::from_hms(2, 0, 0).expect("offset"));
    put_account(store, &a).await;
    assert_eq!(get_account(store, a.id).await, Some(a.clone()));

    // An upsert of the same id with the same key updates name and settings
    // in place; created_at and the key keep their first values.
    let original = a.clone();
    a.name = "Acme Renamed".to_owned();
    a.settings = serde_json::json!({ "locale": "de" });
    a.created_at = ts(1_765_000_200_000_000);
    put_account(store, &a).await;
    let renamed = Account {
        name: a.name.clone(),
        settings: a.settings.clone(),
        ..original
    };
    assert_eq!(get_account(store, a.id).await, Some(renamed.clone()));

    // Another key is refused and changes nothing (own transaction: on
    // PostgreSQL a failed statement aborts the transaction).
    let other_key = Account {
        name: "Acme Hijacked".to_owned(),
        wrapped_key: wrapped(2),
        ..renamed.clone()
    };
    let mut tx = store.begin().await.expect("begin");
    assert_eq!(
        tx.upsert_account(&other_key).await,
        Err(StoreError::Conflict(
            "account key cannot be replaced".to_owned()
        ))
    );
    drop(tx);
    assert_eq!(get_account(store, a.id).await, Some(renamed));

    // A zero fraction roundtrips; nanoseconds come back truncated to the
    // microsecond.
    let mut whole = account("Whole Second");
    whole.created_at = OffsetDateTime::from_unix_timestamp(1_764_999_960).expect("timestamp");
    put_account(store, &whole).await;
    assert_eq!(get_account(store, whole.id).await, Some(whole.clone()));

    let mut fine = account("Nanoseconds");
    fine.created_at =
        OffsetDateTime::from_unix_timestamp_nanos(1_765_000_000_123_456_789).expect("timestamp");
    put_account(store, &fine).await;
    let truncated = Account {
        created_at: ts(1_765_000_000_123_456),
        ..fine.clone()
    };
    assert_eq!(get_account(store, fine.id).await, Some(truncated));

    assert_eq!(get_account(store, AccountId::new()).await, None);
}

async fn user_email_lookup_case_insensitive(store: Arc<dyn Store>) {
    let store = &*store;
    let mut alice = user("Alice.Example@Example.COM", Some("$argon2id$fake-hash"));
    let umlaut = user("Ärger@Example.org", None);
    put_user(store, &alice).await;
    put_user(store, &umlaut).await;

    let mut tx = store.begin().await.expect("begin");
    for probe in [
        "alice.example@example.com",
        "ALICE.EXAMPLE@EXAMPLE.COM",
        "Alice.Example@Example.COM",
    ] {
        let found = tx.find_user_by_email(probe).await.expect("find");
        assert_user_eq(&found.expect("user found by e-mail"), &alice);
    }
    let found = tx
        .find_user_by_email("ärger@example.org")
        .await
        .expect("find");
    assert_user_eq(&found.expect("non-ASCII e-mail found"), &umlaut);
    assert!(
        tx.find_user_by_email("nobody@example.com")
            .await
            .expect("find")
            .is_none()
    );

    // A user without a password roundtrips; an unknown id is None.
    let got = tx.get_user(umlaut.id).await.expect("get user");
    assert_user_eq(&got.expect("user by id"), &umlaut);
    assert!(
        tx.get_user(UserId::new())
            .await
            .expect("get user")
            .is_none()
    );
    tx.rollback().await.expect("rollback");

    // An upsert of the same id with the same e-mail updates in place.
    alice.name = "Alice Renamed".to_owned();
    alice.status = UserStatus::Disabled;
    alice.password_hash = None;
    put_user(store, &alice).await;
    let mut tx = store.begin().await.expect("begin");
    let got = tx.get_user(alice.id).await.expect("get user");
    assert_user_eq(&got.expect("updated user"), &alice);
    tx.rollback().await.expect("rollback");
}

async fn duplicate_email_conflicts(store: Arc<dyn Store>) {
    let store = &*store;
    let bob = user("bob@example.com", None);
    put_user(store, &bob).await;

    // Each attempt in its own transaction: on PostgreSQL a failed statement
    // aborts the transaction.
    for email in ["bob@example.com", "BOB@Example.com"] {
        let other = user(email, None);
        let mut tx = store.begin().await.expect("begin");
        assert_eq!(
            tx.upsert_user(&other).await,
            Err(StoreError::Conflict("email already in use".to_owned())),
            "second user with e-mail {email}"
        );
        drop(tx);
    }

    let mut tx = store.begin().await.expect("begin");
    let found = tx
        .find_user_by_email("bob@example.com")
        .await
        .expect("find");
    assert_user_eq(&found.expect("original user kept"), &bob);
    tx.rollback().await.expect("rollback");
}

async fn one_default_membership_per_user(store: Arc<dyn Store>) {
    let store = &*store;
    let u = user("carol@example.com", None);
    let a = account("Alpha");
    let b = account("Beta");
    put_user(store, &u).await;
    put_account(store, &a).await;
    put_account(store, &b).await;

    let first = Membership {
        user_id: u.id,
        account_id: a.id,
        is_default: true,
        role: Role::Admin,
    };
    let second = Membership {
        user_id: u.id,
        account_id: b.id,
        is_default: true,
        role: Role::Sender,
    };
    let mut tx = store.begin().await.expect("begin");
    tx.upsert_membership(&first).await.expect("first default");
    tx.upsert_membership(&second).await.expect("second default");
    tx.commit().await.expect("commit");

    let got = memberships(store, u.id).await;
    assert_eq!(
        got,
        vec![
            second.clone(),
            Membership {
                is_default: false,
                ..first.clone()
            },
        ]
    );
    assert_eq!(got.iter().filter(|m| m.is_default).count(), 1);
}

async fn memberships_ordered_default_first(store: Arc<dyn Store>) {
    let store = &*store;
    let u = user("dave@example.com", None);
    let gamma = account("Gamma");
    let alpha = account("Alpha");
    // Byte order: upper-case letters sort before lower-case ones.
    let beta = account("beta");
    let zeta = account("Zeta");
    put_user(store, &u).await;
    for a in [&gamma, &alpha, &beta, &zeta] {
        put_account(store, a).await;
    }
    let m = |a: &Account, is_default: bool| Membership {
        user_id: u.id,
        account_id: a.id,
        is_default,
        role: Role::Sender,
    };

    let mut tx = store.begin().await.expect("begin");
    tx.upsert_membership(&m(&beta, false)).await.expect("beta");
    tx.upsert_membership(&m(&gamma, true)).await.expect("gamma");
    tx.upsert_membership(&m(&alpha, false))
        .await
        .expect("alpha");
    tx.upsert_membership(&m(&zeta, false)).await.expect("zeta");
    tx.commit().await.expect("commit");

    assert_eq!(
        memberships(store, u.id).await,
        vec![
            m(&gamma, true),
            m(&alpha, false),
            m(&zeta, false),
            m(&beta, false)
        ]
    );
    assert!(memberships(store, UserId::new()).await.is_empty());
}

async fn blob_meta_scoped_to_account(store: Arc<dyn Store>) {
    let store = &*store;
    let a = account("Owner");
    let b = account("Other");
    put_account(store, &a).await;
    put_account(store, &b).await;

    let meta = BlobMeta {
        id: BlobId::new(),
        account_id: a.id,
        sha256: [0xab; 32],
        size: 5_000_000_000,
        content_type: "application/pdf".to_owned(),
        wrapped_dek: wrapped(3),
        storage_key: "blobs/test/object".to_owned(),
        created_at: ts(1_765_000_300_000_042),
    };
    let mut tx = store.begin().await.expect("begin");
    tx.insert_blob_meta(&meta).await.expect("insert blob");
    tx.commit().await.expect("commit");

    let mut tx = store.begin().await.expect("begin");
    assert_eq!(
        tx.get_blob_meta(a.id, meta.id).await.expect("get blob"),
        Some(meta.clone())
    );
    assert_eq!(
        tx.get_blob_meta(b.id, meta.id).await.expect("get blob"),
        None
    );
    assert_eq!(
        tx.get_blob_meta(a.id, BlobId::new())
            .await
            .expect("get blob"),
        None
    );
    tx.rollback().await.expect("rollback");
}

async fn rollback_discards(store: Arc<dyn Store>) {
    let store = &*store;
    let rolled_back = account("Rolled Back");
    let mut tx = store.begin().await.expect("begin");
    tx.upsert_account(&rolled_back).await.expect("upsert");
    tx.rollback().await.expect("rollback");
    assert_eq!(get_account(store, rolled_back.id).await, None);

    let dropped = account("Dropped");
    let mut tx = store.begin().await.expect("begin");
    tx.upsert_account(&dropped).await.expect("upsert");
    drop(tx);
    assert_eq!(get_account(store, dropped.id).await, None);
}

async fn migrate_is_idempotent(store: Arc<dyn Store>) {
    let store = &*store;
    let a = account("Survivor");
    put_account(store, &a).await;
    store.init_instance("abcdef0123456789").await.expect("init");

    store.migrate().await.expect("second migrate");
    store.migrate().await.expect("third migrate");

    assert_eq!(
        store.instance().await.expect("instance"),
        Some(InstanceInfo {
            master_key_id: "abcdef0123456789".to_owned(),
            schema_version: SCHEMA_VERSION,
        })
    );
    assert_eq!(get_account(store, a.id).await, Some(a));
    store.ping().await.expect("ping");
}

async fn refuses_newer_schema(store: Arc<dyn Store>) {
    let store = &*store;
    store.init_instance("abcdef0123456789").await.expect("init");
    force_schema_version(store, 999)
        .await
        .expect("force version");

    assert_eq!(
        store.migrate().await,
        Err(StoreError::SchemaTooNew {
            db: 999,
            binary: SCHEMA_VERSION,
        })
    );
    // Nothing changed: the recorded version is still the newer one.
    assert_eq!(
        store.instance().await.expect("instance"),
        Some(InstanceInfo {
            master_key_id: "abcdef0123456789".to_owned(),
            schema_version: 999,
        })
    );
}

async fn init_instance_once(store: Arc<dyn Store>) {
    let store = &*store;
    assert_eq!(store.instance().await.expect("instance"), None);
    store.init_instance("1111111111111111").await.expect("init");
    assert_eq!(
        store.init_instance("2222222222222222").await,
        Err(StoreError::Conflict(
            "instance already initialised".to_owned()
        ))
    );
    assert_eq!(
        store.instance().await.expect("instance"),
        Some(InstanceInfo {
            master_key_id: "1111111111111111".to_owned(),
            schema_version: SCHEMA_VERSION,
        })
    );
}

async fn timestamps_before_2000_truncate_toward_earlier(store: Arc<dyn Store>) {
    let store = &*store;
    // -1 ns (1969-12-31T23:59:59.999999999Z) lies in the microsecond that
    // starts at -1000 ns; it must not be rounded up to 1970-01-01T00:00:00Z.
    let mut a = account("Before Epoch");
    a.created_at = OffsetDateTime::from_unix_timestamp_nanos(-1).expect("timestamp");
    put_account(store, &a).await;
    let truncated = Account {
        created_at: OffsetDateTime::from_unix_timestamp_nanos(-1_000).expect("timestamp"),
        ..a.clone()
    };
    assert_eq!(get_account(store, a.id).await, Some(truncated));
}

// ---- jobs ----

/// A lease long enough that it never runs out during a case.
const LONG: Duration = Duration::from_secs(600);

/// A lease short enough to wait out; [`WAIT_OUT`] is longer.
const SHORT: Duration = Duration::from_millis(1000);
const WAIT_OUT: Duration = Duration::from_millis(1600);

async fn enqueue(store: &dyn Store, job: NewJob) -> JobId {
    let mut tx = store.begin().await.expect("begin");
    let id = tx.enqueue_job(job).await.expect("enqueue");
    tx.commit().await.expect("commit");
    id
}

fn job(kind: &str) -> NewJob {
    NewJob::new(kind, serde_json::json!({ "n": 1, "text": "payload" }))
}

async fn claim(store: &dyn Store, worker: &str, kinds: &[&str], max: u32) -> Vec<JobId> {
    store
        .claim_jobs(worker, kinds, max, LONG)
        .await
        .expect("claim")
        .iter()
        .map(|j| j.id)
        .collect()
}

/// Asserts that `t` lies within two seconds of `now + offset`.
fn assert_near(t: OffsetDateTime, offset: Duration, what: &str) {
    let want = OffsetDateTime::now_utc() + offset;
    let diff = (t - want).abs();
    assert!(
        diff < time::Duration::seconds(2),
        "{what}: {t} is not within 2 s of {want}"
    );
}

async fn enqueue_in_tx_visible_after_commit(store: Arc<dyn Store>) {
    let store = &*store;
    let mut tx = store.begin().await.expect("begin");
    let id = tx.enqueue_job(job("mail")).await.expect("enqueue");
    // Not visible outside the transaction before the commit. (SQLite's
    // single writer would make a claim wait here; PostgreSQL can claim.)
    assert_eq!(store.get_job(id).await.expect("get job"), None);
    if store.driver() == Driver::Postgres {
        assert!(claim(store, "w1", &["mail"], 10).await.is_empty());
    }
    tx.commit().await.expect("commit");

    let got = store.get_job(id).await.expect("get job").expect("job");
    assert_eq!(got.status, JobStatus::Queued);
    assert_eq!(got.attempts, 0);
    assert_eq!(got.max_attempts, 10);
    assert_eq!(got.kind, "mail");
    assert_eq!(
        got.payload,
        serde_json::json!({ "n": 1, "text": "payload" })
    );
    assert_eq!(got.last_error, None);
    assert_near(got.run_at, Duration::ZERO, "run_at of a job without one");

    let claimed = store
        .claim_jobs("w1", &["mail"], 10, LONG)
        .await
        .expect("claim");
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].id, id);
    assert_eq!(claimed[0].status, JobStatus::Running);
    assert_eq!(claimed[0].attempts, 1);
    assert!(claim(store, "w2", &["mail"], 10).await.is_empty());
    assert_eq!(store.get_job(JobId::new()).await.expect("get job"), None);
}

async fn rolled_back_job_never_runs(store: Arc<dyn Store>) {
    let store = &*store;
    let mut tx = store.begin().await.expect("begin");
    let rolled_back = tx.enqueue_job(job("mail")).await.expect("enqueue");
    tx.rollback().await.expect("rollback");

    let mut tx = store.begin().await.expect("begin");
    let dropped = tx.enqueue_job(job("mail")).await.expect("enqueue");
    drop(tx);

    assert!(claim(store, "w1", &["mail"], 10).await.is_empty());
    assert_eq!(store.get_job(rolled_back).await.expect("get job"), None);
    assert_eq!(store.get_job(dropped).await.expect("get job"), None);

    // A job that can never run is refused.
    let mut zero = job("mail");
    zero.max_attempts = 0;
    let mut tx = store.begin().await.expect("begin");
    assert!(matches!(tx.enqueue_job(zero).await, Err(StoreError::Db(_))));
    drop(tx);
}

async fn claim_respects_run_at_and_kind(store: Arc<dyn Store>) {
    let store = &*store;
    let a = enqueue(store, job("a")).await;
    let b = enqueue(store, job("b")).await;
    let mut later = job("a");
    later.run_at = Some(OffsetDateTime::now_utc() + time::Duration::hours(1));
    let later = enqueue(store, later).await;
    let mut past = job("a");
    past.run_at = Some(OffsetDateTime::now_utc() - time::Duration::hours(1));
    let past = enqueue(store, past).await;

    assert!(claim(store, "w1", &[], 10).await.is_empty(), "no kinds");
    assert!(claim(store, "w1", &["a"], 0).await.is_empty(), "max 0");
    // Oldest run_at first, at most `max`.
    assert_eq!(claim(store, "w1", &["a"], 1).await, vec![past]);
    assert_eq!(claim(store, "w1", &["a"], 10).await, vec![a]);
    assert_eq!(claim(store, "w1", &["c", "b"], 10).await, vec![b]);
    assert!(claim(store, "w1", &["a", "b"], 10).await.is_empty());

    let got = store.get_job(later).await.expect("get job").expect("job");
    assert_eq!(got.status, JobStatus::Queued);
    assert_eq!(got.attempts, 0);
}

async fn expired_lease_reclaimed(store: Arc<dyn Store>) {
    let store = &*store;
    let again = enqueue(store, job("work")).await;
    let mut last = job("work");
    last.max_attempts = 1;
    let last = enqueue(store, last).await;

    let first = store
        .claim_jobs("w1", &["work"], 10, SHORT)
        .await
        .expect("claim");
    assert_eq!(first.len(), 2);
    // While the lease holds, nobody else gets the jobs.
    assert!(claim(store, "w2", &["work"], 10).await.is_empty());

    tokio::time::sleep(WAIT_OUT).await;
    // Never back to the worker that held it: a stalled handler of w1 may
    // still be running it.
    assert!(claim(store, "w1", &["work"], 10).await.is_empty());
    let second = store
        .claim_jobs("w2", &["work"], 10, LONG)
        .await
        .expect("claim");
    assert_eq!(second.len(), 1, "only the job with attempts left");
    assert_eq!(second[0].id, again);
    assert_eq!(second[0].attempts, 2);
    assert_eq!(second[0].status, JobStatus::Running);

    // The lease ran out on the last attempt: failed, not run again.
    let got = store.get_job(last).await.expect("get job").expect("job");
    assert_eq!(got.status, JobStatus::Failed);
    assert_eq!(got.attempts, 1);
    assert_eq!(got.last_error.as_deref(), Some(LEASE_EXPIRED_ERROR));
}

async fn heartbeat_after_reclaim_is_lease_lost(store: Arc<dyn Store>) {
    let store = &*store;
    let kept = enqueue(store, job("work")).await;
    let lost = enqueue(store, job("work")).await;
    let claimed = store
        .claim_jobs("w1", &["work"], 10, SHORT)
        .await
        .expect("claim");
    assert_eq!(claimed.len(), 2);

    // A heartbeat extends the lease of one job.
    store.heartbeat(kept, "w1", LONG).await.expect("heartbeat");
    tokio::time::sleep(WAIT_OUT).await;
    assert_eq!(claim(store, "w2", &["work"], 10).await, vec![lost]);

    assert_eq!(
        store.heartbeat(lost, "w1", LONG).await,
        Err(StoreError::LeaseLost)
    );
    assert_eq!(
        store.complete_job(lost, "w1").await,
        Err(StoreError::LeaseLost)
    );
    assert_eq!(
        store.fail_job(lost, "w1", "late", false).await,
        Err(StoreError::LeaseLost)
    );
    assert_eq!(
        store.heartbeat(JobId::new(), "w1", LONG).await,
        Err(StoreError::NotFound)
    );

    store.heartbeat(lost, "w2", LONG).await.expect("heartbeat");
    store.complete_job(lost, "w2").await.expect("complete");
    store.heartbeat(kept, "w1", LONG).await.expect("heartbeat");
    store.complete_job(kept, "w1").await.expect("complete");
    for id in [kept, lost] {
        let got = store.get_job(id).await.expect("get job").expect("job");
        assert_eq!(got.status, JobStatus::Done);
    }
    // A finished job is held by nobody.
    assert_eq!(
        store.complete_job(kept, "w1").await,
        Err(StoreError::LeaseLost)
    );
    assert!(claim(store, "w3", &["work"], 10).await.is_empty());
}

async fn fail_backoff_schedule(store: Arc<dyn Store>) {
    let store = &*store;
    let id = enqueue(store, job("work")).await;
    for (attempt, wait_secs) in [(1, 5), (2, 10), (3, 20)] {
        assert_eq!(claim(store, "w1", &["work"], 1).await, vec![id]);
        store
            .fail_job(id, "w1", &format!("attempt {attempt} failed"), false)
            .await
            .expect("fail");
        let got = store.get_job(id).await.expect("get job").expect("job");
        assert_eq!(got.status, JobStatus::Queued);
        assert_eq!(got.attempts, attempt);
        assert_eq!(
            got.last_error.as_deref(),
            Some(format!("attempt {attempt} failed").as_str())
        );
        assert_near(
            got.run_at,
            Duration::from_secs(wait_secs),
            &format!("run_at after attempt {attempt}"),
        );
        // Not due yet; then made due by hand.
        assert!(claim(store, "w1", &["work"], 1).await.is_empty());
        store
            .force_job_run_at(id, OffsetDateTime::now_utc() - time::Duration::seconds(1))
            .await
            .expect("force run_at");
    }
}

async fn permanent_failure_stops(store: Arc<dyn Store>) {
    let store = &*store;
    let id = enqueue(store, job("work")).await;
    assert_eq!(claim(store, "w1", &["work"], 1).await, vec![id]);
    store
        .fail_job(id, "w1", "bad input", true)
        .await
        .expect("fail");
    let got = store.get_job(id).await.expect("get job").expect("job");
    assert_eq!(got.status, JobStatus::Failed);
    assert_eq!(got.attempts, 1);
    assert_eq!(got.last_error.as_deref(), Some("bad input"));
    store
        .force_job_run_at(id, OffsetDateTime::now_utc() - time::Duration::seconds(1))
        .await
        .expect("force run_at");
    assert!(claim(store, "w1", &["work"], 1).await.is_empty());
    assert_eq!(
        store.fail_job(id, "w1", "again", false).await,
        Err(StoreError::LeaseLost)
    );
}

async fn max_attempts_marks_failed(store: Arc<dyn Store>) {
    let store = &*store;
    let mut two = job("work");
    two.max_attempts = 2;
    let id = enqueue(store, two).await;

    assert_eq!(claim(store, "w1", &["work"], 1).await, vec![id]);
    store.fail_job(id, "w1", "one", false).await.expect("fail");
    assert_eq!(
        store.get_job(id).await.expect("get").expect("job").status,
        JobStatus::Queued
    );
    store
        .force_job_run_at(id, OffsetDateTime::now_utc() - time::Duration::seconds(1))
        .await
        .expect("force run_at");

    assert_eq!(claim(store, "w1", &["work"], 1).await, vec![id]);
    // U+0000 is kept as U+FFFD (PostgreSQL refuses it in text).
    store
        .fail_job(id, "w1", "two\0", false)
        .await
        .expect("fail");
    let got = store.get_job(id).await.expect("get").expect("job");
    assert_eq!(got.status, JobStatus::Failed);
    assert_eq!(got.attempts, 2);
    assert_eq!(got.last_error.as_deref(), Some("two\u{FFFD}"));
    store
        .force_job_run_at(id, OffsetDateTime::now_utc() - time::Duration::seconds(1))
        .await
        .expect("force run_at");
    assert!(claim(store, "w1", &["work"], 1).await.is_empty());
}

async fn dedupe_key_collapses(store: Arc<dyn Store>) {
    let store = &*store;
    let keyed = |key: &str| NewJob {
        dedupe_key: Some(key.to_owned()),
        ..job("sync")
    };
    let first = enqueue(store, keyed("account-1")).await;
    assert_eq!(enqueue(store, keyed("account-1")).await, first);
    let other = enqueue(store, keyed("account-2")).await;
    assert_ne!(other, first);

    // Twice in one transaction, too.
    let mut tx = store.begin().await.expect("begin");
    let third = tx.enqueue_job(keyed("account-3")).await.expect("enqueue");
    assert_eq!(
        tx.enqueue_job(keyed("account-3")).await.expect("enqueue"),
        third
    );
    tx.commit().await.expect("commit");

    // Jobs without a key never collapse.
    let plain_a = enqueue(store, job("sync")).await;
    let plain_b = enqueue(store, job("sync")).await;
    assert_ne!(plain_a, plain_b);

    let mut claimed = claim(store, "w1", &["sync"], 100).await;
    claimed.sort();
    let mut want = vec![first, other, third, plain_a, plain_b];
    want.sort();
    assert_eq!(claimed, want);

    // Still collapses while running; a new job once the old one is done.
    assert_eq!(enqueue(store, keyed("account-1")).await, first);
    store.complete_job(first, "w1").await.expect("complete");
    let next = enqueue(store, keyed("account-1")).await;
    assert_ne!(next, first);
}

async fn concurrent_claims_are_disjoint(store: Arc<dyn Store>) {
    let mut tx = store.begin().await.expect("begin");
    for _ in 0..100 {
        tx.enqueue_job(job("bulk")).await.expect("enqueue");
    }
    tx.commit().await.expect("commit");

    let mut tasks = tokio::task::JoinSet::new();
    for worker in 0..8 {
        let store = Arc::clone(&store);
        tasks.spawn(async move {
            let name = format!("worker-{worker}");
            let mut mine = Vec::new();
            loop {
                let got = store
                    .claim_jobs(&name, &["bulk"], 5, LONG)
                    .await
                    .expect("claim");
                if got.is_empty() {
                    break;
                }
                assert!(got.len() <= 5, "at most max jobs per claim");
                mine.extend(got.into_iter().map(|j| j.id));
            }
            mine
        });
    }
    let mut all = Vec::new();
    while let Some(done) = tasks.join_next().await {
        all.extend(done.expect("claim task"));
    }
    let distinct: HashSet<JobId> = all.iter().copied().collect();
    assert_eq!(all.len(), 100, "every job claimed exactly once");
    assert_eq!(distinct.len(), 100, "no job claimed twice");
}

async fn concurrent_reclaims_are_disjoint(store: Arc<dyn Store>) {
    let mut tx = store.begin().await.expect("begin");
    for _ in 0..40 {
        tx.enqueue_job(job("bulk")).await.expect("enqueue");
    }
    tx.commit().await.expect("commit");
    let first = store
        .claim_jobs("crashed", &["bulk"], 40, SHORT)
        .await
        .expect("claim");
    assert_eq!(first.len(), 40);
    tokio::time::sleep(WAIT_OUT).await;

    // Every lease ran out at once; eight workers race for the jobs.
    let mut tasks = tokio::task::JoinSet::new();
    for worker in 0..8 {
        let store = Arc::clone(&store);
        tasks.spawn(async move {
            let name = format!("worker-{worker}");
            let mut mine = Vec::new();
            loop {
                let got = store
                    .claim_jobs(&name, &["bulk"], 3, LONG)
                    .await
                    .expect("claim");
                if got.is_empty() {
                    break;
                }
                for j in &got {
                    assert_eq!(j.attempts, 2, "a reclaim is the second attempt");
                }
                mine.extend(got.into_iter().map(|j| j.id));
            }
            mine
        });
    }
    let mut all = Vec::new();
    while let Some(done) = tasks.join_next().await {
        all.extend(done.expect("claim task"));
    }
    let distinct: HashSet<JobId> = all.iter().copied().collect();
    assert_eq!(all.len(), 40, "every job reclaimed exactly once");
    assert_eq!(distinct.len(), 40, "no job reclaimed twice");
}

async fn invalid_jobs_and_leases_refused(store: Arc<dyn Store>) {
    let store = &*store;
    let id = enqueue(store, job("work")).await;
    for lease in [Duration::ZERO, Duration::from_millis(999)] {
        assert!(matches!(
            store.claim_jobs("w1", &["work"], 1, lease).await,
            Err(StoreError::Db(_))
        ));
    }
    assert_eq!(claim(store, "w1", &["work"], 1).await, vec![id]);
    assert!(matches!(
        store.heartbeat(id, "w1", Duration::ZERO).await,
        Err(StoreError::Db(_))
    ));
    // U+0000 in a worker name or kind is refused on both drivers.
    assert!(matches!(
        store.claim_jobs("w\0", &["work"], 1, LONG).await,
        Err(StoreError::Db(_))
    ));
    assert!(matches!(
        store.claim_jobs("w1", &["wo\0rk"], 1, LONG).await,
        Err(StoreError::Db(_))
    ));
    assert!(matches!(
        store.heartbeat(id, "w\0", LONG).await,
        Err(StoreError::Db(_))
    ));
    assert!(matches!(
        store.complete_job(id, "w\0").await,
        Err(StoreError::Db(_))
    ));
    assert!(matches!(
        store.fail_job(id, "w\0", "x", false).await,
        Err(StoreError::Db(_))
    ));

    // U+0000 is refused before any statement runs, so the transaction
    // stays usable on PostgreSQL too.
    let mut tx = store.begin().await.expect("begin");
    let nul_payload = NewJob::new("work", serde_json::json!({ "text": "a\0b" }));
    assert!(matches!(
        tx.enqueue_job(nul_payload).await,
        Err(StoreError::Db(_))
    ));
    let nul_kind = NewJob::new("wo\0rk", serde_json::json!({}));
    assert!(matches!(
        tx.enqueue_job(nul_kind).await,
        Err(StoreError::Db(_))
    ));
    let fine = tx.enqueue_job(job("work")).await.expect("enqueue");
    tx.commit().await.expect("commit");
    assert!(store.get_job(fine).await.expect("get job").is_some());
}
