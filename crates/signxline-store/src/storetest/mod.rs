//! The shared test suite that every driver must pass.
//!
//! A driver's integration test calls [`run_all`] with a factory that opens
//! a fresh, empty store on each call.

use std::sync::Arc;

use signxline_core::{AccountId, BlobId, Secret, UserId, WrappedKey};
use time::{OffsetDateTime, UtcOffset};

use crate::{
    Account, BlobMeta, InstanceInfo, Membership, Role, SCHEMA_VERSION, Store, StoreError, User,
    UserStatus,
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
