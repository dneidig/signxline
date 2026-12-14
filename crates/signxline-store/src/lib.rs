//! Storage for signxline: store traits, SQLite and PostgreSQL drivers,
//! blobs and the job queue.
#![forbid(unsafe_code)]

pub mod blobs;
mod convert;
mod error;
pub mod jobs;
pub mod postgres;
pub mod sqlite;
#[cfg(feature = "storetest")]
pub mod storetest;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use signxline_core::{AccountId, BlobId, JobId, Secret, UserId, WrappedKey};
use time::OffsetDateTime;

pub use blobs::{BlobConfig, BlobError, Blobs};
pub use error::StoreError;
pub use jobs::{Job, JobStatus, NewJob};
pub use postgres::PgStore;
pub use sqlite::SqliteStore;

/// Opens the store a database URL names: `sqlite:` for SQLite,
/// `postgres:` or `postgresql:` for PostgreSQL. Any other scheme fails with
/// [`StoreError::Db`]; the error text never repeats the URL. It does not
/// migrate.
pub async fn store_from_url(url: &str) -> Result<Arc<dyn Store>, StoreError> {
    let store: Arc<dyn Store> = if url.starts_with("sqlite:") {
        Arc::new(SqliteStore::open(url).await?)
    } else if url.starts_with("postgres:") || url.starts_with("postgresql:") {
        Arc::new(PgStore::open(url).await?)
    } else {
        return Err(StoreError::Db("unsupported database URL scheme".to_owned()));
    };
    Ok(store)
}

/// The highest migration number this binary knows.
pub const SCHEMA_VERSION: i64 = 2;

/// The database behind a [`Store`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// SQLite, in WAL mode.
    Sqlite,
    /// PostgreSQL 15 or later.
    Postgres,
}

/// An account: the owner of envelopes, blobs and settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    /// The account's id.
    pub id: AccountId,
    /// The display name.
    pub name: String,
    /// The account key, wrapped by the instance master key.
    pub wrapped_key: WrappedKey,
    /// Account settings as free-form JSON.
    pub settings: serde_json::Value,
    /// When the account was created.
    pub created_at: OffsetDateTime,
}

/// Whether a user may sign in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserStatus {
    /// The user may sign in.
    Active,
    /// The user may not sign in.
    Disabled,
}

/// A user. E-mail addresses are unique regardless of letter case.
#[derive(Debug, Clone)]
pub struct User {
    /// The user's id.
    pub id: UserId,
    /// The e-mail address as entered.
    pub email: String,
    /// The display name.
    pub name: String,
    /// The password hash, if the user has a password.
    pub password_hash: Option<Secret>,
    /// Whether the user may sign in.
    pub status: UserStatus,
    /// When the user was created.
    pub created_at: OffsetDateTime,
}

/// A user's role in one account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Manages the account.
    Admin,
    /// Sends envelopes.
    Sender,
}

/// A user's membership in an account. A user has at most one default.
#[derive(Debug, Clone, PartialEq)]
pub struct Membership {
    /// The member.
    pub user_id: UserId,
    /// The account.
    pub account_id: AccountId,
    /// Whether this is the user's default account.
    pub is_default: bool,
    /// The user's role in the account.
    pub role: Role,
}

/// What the store knows about one encrypted blob.
#[derive(Debug, Clone, PartialEq)]
pub struct BlobMeta {
    /// The blob's id.
    pub id: BlobId,
    /// The account that owns the blob.
    pub account_id: AccountId,
    /// SHA-256 of the plaintext.
    pub sha256: [u8; 32],
    /// Size of the plaintext in bytes.
    pub size: u64,
    /// The media type of the plaintext.
    pub content_type: String,
    /// The data key, wrapped by the account key.
    pub wrapped_dek: WrappedKey,
    /// Where the blob storage keeps the ciphertext.
    pub storage_key: String,
    /// When the blob was stored.
    pub created_at: OffsetDateTime,
}

/// The instance record, written once at initialisation.
#[derive(Debug, Clone, PartialEq)]
pub struct InstanceInfo {
    /// The id of the master key the instance was initialised with.
    pub master_key_id: String,
    /// The schema version recorded in the database.
    pub schema_version: i64,
}

/// A database driver. Timestamps are kept to the microsecond: anything
/// finer is truncated on write.
#[async_trait]
pub trait Store: Send + Sync {
    /// Which database this is.
    fn driver(&self) -> Driver;

    /// Applies every migration the database lacks, in one transaction.
    /// Fails with [`StoreError::SchemaTooNew`] and changes nothing when the
    /// database is newer than this binary. Refuses a database that holds
    /// other tables but no schema record. Running it twice is a no-op.
    async fn migrate(&self) -> Result<(), StoreError>;

    /// Starts a write transaction. Dropping it without
    /// [`Tx::commit`] rolls it back. SQLite runs one write transaction at a
    /// time; PostgreSQL runs them side by side at READ COMMITTED, so a
    /// caller that reads and then writes must not assume that nothing
    /// changed in between.
    async fn begin(&self) -> Result<Box<dyn Tx + '_>, StoreError>;

    /// Checks that the database answers.
    async fn ping(&self) -> Result<(), StoreError>;

    /// The instance record, or `None` before initialisation.
    async fn instance(&self) -> Result<Option<InstanceInfo>, StoreError>;

    /// Writes the instance record. Fails with [`StoreError::Conflict`] if
    /// one already exists.
    async fn init_instance(&self, master_key_id: &str) -> Result<(), StoreError>;

    /// Claims up to `max` jobs of the given kinds for `worker`, for `lease`.
    /// A job is claimable when it is queued and due, or running with a
    /// lease that ran out (its worker is taken to have crashed). Each claim
    /// counts as an attempt: the returned jobs are running, with `attempts`
    /// already raised. Before claiming, a running job whose lease ran out
    /// on its last attempt is marked failed with [`jobs::LEASE_EXPIRED_ERROR`].
    /// Concurrent claims, also from other processes, never return the same
    /// job while its lease holds. No kinds or `max` 0 claim nothing.
    ///
    /// `worker` must name one claimer, unique across processes and across
    /// restarts: the store tells leases apart by it alone. A job whose lease
    /// ran out is never handed back to the worker that held it, so that a
    /// stalled handler of that worker and a new one never run it at once.
    /// A lease shorter than [`jobs::MIN_LEASE`] is refused, here and in
    /// [`Store::heartbeat`].
    async fn claim_jobs(
        &self,
        worker: &str,
        kinds: &[&str],
        max: u32,
        lease: Duration,
    ) -> Result<Vec<Job>, StoreError>;

    /// Renews `worker`'s lease on the job to `lease` from now. Fails with
    /// [`StoreError::LeaseLost`] when the job is not running under this
    /// worker (another worker claimed it, or it ended), and with
    /// [`StoreError::NotFound`] when there is no such job.
    async fn heartbeat(&self, id: JobId, worker: &str, lease: Duration) -> Result<(), StoreError>;

    /// Marks the job done. Fails like [`Store::heartbeat`] when `worker`
    /// does not hold it.
    async fn complete_job(&self, id: JobId, worker: &str) -> Result<(), StoreError>;

    /// Records a failed attempt. The job is queued again after
    /// [`jobs::retry_backoff`] of its attempts, or marked failed when
    /// `permanent` is set or it has used all its attempts. `error` is kept
    /// as the job's `last_error` (see [`jobs::MAX_ERROR_CHARS`]); it must
    /// hold no secret. Fails like [`Store::heartbeat`] when `worker` does
    /// not hold the job.
    async fn fail_job(
        &self,
        id: JobId,
        worker: &str,
        error: &str,
        permanent: bool,
    ) -> Result<(), StoreError>;

    /// The job with this id, if any.
    async fn get_job(&self, id: JobId) -> Result<Option<Job>, StoreError>;

    /// Test hook: overwrites the recorded schema version.
    #[cfg(feature = "storetest")]
    #[doc(hidden)]
    async fn force_schema_version(&self, version: i64) -> Result<(), StoreError>;

    /// Test hook: overwrites a job's `run_at`.
    #[cfg(feature = "storetest")]
    #[doc(hidden)]
    async fn force_job_run_at(&self, id: JobId, run_at: OffsetDateTime) -> Result<(), StoreError>;
}

/// One database transaction. After any error the caller must roll the
/// transaction back (or drop it) and not go on using it: PostgreSQL aborts
/// a transaction at its first failed statement. Texts and JSON strings
/// must not hold U+0000: PostgreSQL refuses it with an error, SQLite stores
/// it.
#[async_trait]
pub trait Tx: Send {
    /// Inserts the account. For an existing id it updates `name` and
    /// `settings` only; `created_at` keeps its first value. If the stored
    /// `wrapped_key` differs from the given one it fails with
    /// [`StoreError::Conflict`] and changes nothing: an account key is
    /// never replaced.
    async fn upsert_account(&mut self, account: &Account) -> Result<(), StoreError>;

    /// The account with this id, if any.
    async fn get_account(&mut self, id: AccountId) -> Result<Option<Account>, StoreError>;

    /// Inserts the user, or updates every field of the one with its id.
    /// Fails with [`StoreError::Conflict`] if another user has the same
    /// e-mail address in any letter case.
    async fn upsert_user(&mut self, user: &User) -> Result<(), StoreError>;

    /// The user with this id, if any.
    async fn get_user(&mut self, id: UserId) -> Result<Option<User>, StoreError>;

    /// The user with this e-mail address in any letter case, if any.
    async fn find_user_by_email(&mut self, email: &str) -> Result<Option<User>, StoreError>;

    /// Inserts or updates the membership. A new default clears the user's
    /// other default in the same call.
    async fn upsert_membership(&mut self, membership: &Membership) -> Result<(), StoreError>;

    /// The user's memberships: the default first, then by account name in
    /// byte order, then by account id.
    async fn memberships_for_user(&mut self, user: UserId) -> Result<Vec<Membership>, StoreError>;

    /// Records a new blob.
    async fn insert_blob_meta(&mut self, meta: &BlobMeta) -> Result<(), StoreError>;

    /// The blob with this id, if it belongs to this account.
    async fn get_blob_meta(
        &mut self,
        account: AccountId,
        blob: BlobId,
    ) -> Result<Option<BlobMeta>, StoreError>;

    /// Enqueues a job, which becomes claimable when the transaction
    /// commits. With a `dedupe_key` that a queued or running job already
    /// has, nothing is inserted and that job's id is returned. Dedupe keys
    /// are one namespace for all kinds. A `max_attempts` of 0 is refused,
    /// and so is U+0000 in the kind, the key or the payload (PostgreSQL
    /// cannot store it).
    async fn enqueue_job(&mut self, job: NewJob) -> Result<JobId, StoreError>;

    /// Commits the transaction.
    async fn commit(self: Box<Self>) -> Result<(), StoreError>;

    /// Rolls the transaction back.
    async fn rollback(self: Box<Self>) -> Result<(), StoreError>;
}
