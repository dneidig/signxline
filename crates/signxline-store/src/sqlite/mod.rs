//! The SQLite driver: one database file in WAL mode, shared through a pool.

use std::str::FromStr;
use std::time::Duration;

use async_trait::async_trait;
use serde::Serialize;
use serde::de::DeserializeOwned;
use signxline_core::{AccountId, BlobId, JobId, Secret, UserId};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteRow,
};
use sqlx::{Decode, Row, Sqlite, Transaction, Type};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::convert::{
    corrupt, parse_id, role_from_text, role_to_text, status_from_text, status_to_text,
    ts_utc_micros,
};
use crate::error::from_sqlx;
use crate::jobs::{
    self, LEASE_EXPIRED_ERROR, add_duration, check_lease, check_names, check_new_job, clean_error,
    count_from_db, retry_after_failure,
};
use crate::{
    Account, BlobMeta, Driver, InstanceInfo, Job, Membership, NewJob, SCHEMA_VERSION, Store,
    StoreError, Tx, User,
};

/// The columns `job_from_row` reads, for `concat!`.
macro_rules! job_columns {
    () => {
        "id, kind, payload, attempts, max_attempts, status, run_at, last_error"
    };
}

/// The embedded migrations, by number, in order.
const MIGRATIONS: &[(i64, &str)] = &[
    (
        1,
        include_str!("../../migrations/sqlite/0001_foundation.sql"),
    ),
    (2, include_str!("../../migrations/sqlite/0002_jobs.sql")),
];

/// A [`Store`] on one SQLite database file.
pub struct SqliteStore {
    pool: SqlitePool,
}

impl SqliteStore {
    /// Opens (and creates, if missing) the database at `url`, for example
    /// `sqlite:///var/lib/signxline/db.sqlite`. Sets WAL mode, foreign keys
    /// and a 5 s busy timeout. It does not migrate.
    pub async fn open(url: &str) -> Result<SqliteStore, StoreError> {
        let options = SqliteConnectOptions::from_str(url)
            .map_err(|_| StoreError::Db("invalid SQLite URL".to_owned()))?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .connect_with(options)
            .await
            .map_err(db)?;
        Ok(SqliteStore { pool })
    }
}

/// Maps an error that has no conflict description.
fn db(err: sqlx::Error) -> StoreError {
    from_sqlx(err, None)
}

/// Reads one column, mapping a failure to a safe [`StoreError`].
fn col<'r, T>(row: &'r SqliteRow, name: &str) -> Result<T, StoreError>
where
    T: Decode<'r, Sqlite> + Type<Sqlite>,
{
    row.try_get::<T, _>(name).map_err(db)
}

/// Fixed-width UTC text, `YYYY-MM-DDTHH:MM:SS.ffffffZ`, truncated to the
/// microsecond, so that text order is time order. Valid RFC 3339.
fn ts_to_text(t: OffsetDateTime) -> Result<String, StoreError> {
    let u = ts_utc_micros(t)?;
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z",
        u.year(),
        u8::from(u.month()),
        u.day(),
        u.hour(),
        u.minute(),
        u.second(),
        u.microsecond()
    ))
}

fn ts_from_text(s: &str) -> Result<OffsetDateTime, StoreError> {
    OffsetDateTime::parse(s, &Rfc3339).map_err(|_| corrupt("timestamp"))
}

fn json_to_text<T: Serialize>(value: &T) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|_| StoreError::Db("could not encode JSON".to_owned()))
}

fn json_from_text<T: DeserializeOwned>(s: &str, what: &str) -> Result<T, StoreError> {
    serde_json::from_str(s).map_err(|_| corrupt(what))
}

fn bool_from_int(v: i64, what: &str) -> Result<bool, StoreError> {
    match v {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(corrupt(what)),
    }
}

fn account_from_row(row: &SqliteRow) -> Result<Account, StoreError> {
    Ok(Account {
        id: parse_id(&col::<String>(row, "id")?, "account id")?,
        name: col(row, "name")?,
        wrapped_key: json_from_text(&col::<String>(row, "wrapped_key")?, "wrapped key")?,
        settings: json_from_text(&col::<String>(row, "settings")?, "settings")?,
        created_at: ts_from_text(&col::<String>(row, "created_at")?)?,
    })
}

fn user_from_row(row: &SqliteRow) -> Result<User, StoreError> {
    Ok(User {
        id: parse_id(&col::<String>(row, "id")?, "user id")?,
        email: col(row, "email")?,
        name: col(row, "name")?,
        password_hash: col::<Option<String>>(row, "password_hash")?.map(Secret),
        status: status_from_text(&col::<String>(row, "status")?)?,
        created_at: ts_from_text(&col::<String>(row, "created_at")?)?,
    })
}

fn membership_from_row(row: &SqliteRow) -> Result<Membership, StoreError> {
    Ok(Membership {
        user_id: parse_id(&col::<String>(row, "user_id")?, "user id")?,
        account_id: parse_id(&col::<String>(row, "account_id")?, "account id")?,
        is_default: bool_from_int(col(row, "is_default")?, "default flag")?,
        role: role_from_text(&col::<String>(row, "role")?)?,
    })
}

fn blob_from_row(row: &SqliteRow) -> Result<BlobMeta, StoreError> {
    let sha256: Vec<u8> = col(row, "sha256")?;
    let size: i64 = col(row, "size")?;
    Ok(BlobMeta {
        id: parse_id(&col::<String>(row, "id")?, "blob id")?,
        account_id: parse_id(&col::<String>(row, "account_id")?, "account id")?,
        sha256: <[u8; 32]>::try_from(sha256.as_slice()).map_err(|_| corrupt("sha256"))?,
        size: u64::try_from(size).map_err(|_| corrupt("blob size"))?,
        content_type: col(row, "content_type")?,
        wrapped_dek: json_from_text(&col::<String>(row, "wrapped_dek")?, "wrapped key")?,
        storage_key: col(row, "storage_key")?,
        created_at: ts_from_text(&col::<String>(row, "created_at")?)?,
    })
}

fn job_from_row(row: &SqliteRow) -> Result<Job, StoreError> {
    Ok(Job {
        id: parse_id(&col::<String>(row, "id")?, "job id")?,
        kind: col(row, "kind")?,
        payload: json_from_text(&col::<String>(row, "payload")?, "job payload")?,
        attempts: count_from_db(col(row, "attempts")?, "job attempts")?,
        max_attempts: count_from_db(col(row, "max_attempts")?, "job max_attempts")?,
        status: jobs::status_from_text(&col::<String>(row, "status")?)?,
        run_at: ts_from_text(&col::<String>(row, "run_at")?)?,
        last_error: col(row, "last_error")?,
    })
}

impl SqliteStore {
    /// The error for a job that `worker` does not hold: `NotFound` when
    /// there is no such job, `LeaseLost` otherwise.
    async fn not_held(&self, id: JobId) -> StoreError {
        match sqlx::query("SELECT 1 FROM job WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
        {
            Ok(Some(_)) => StoreError::LeaseLost,
            Ok(None) => StoreError::NotFound,
            Err(e) => db(e),
        }
    }
}

#[async_trait]
impl Store for SqliteStore {
    fn driver(&self) -> Driver {
        Driver::Sqlite
    }

    async fn migrate(&self) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;

        let has_meta = sqlx::query("SELECT 1 FROM sqlite_master WHERE type = ? AND name = ?")
            .bind("table")
            .bind("schema_meta")
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .is_some();
        let current = if has_meta {
            let row = sqlx::query("SELECT version FROM schema_meta WHERE id = 1")
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or_else(|| StoreError::Db("schema_meta has no version row".to_owned()))?;
            col::<i64>(&row, "version")?
        } else {
            // A file without schema_meta must be empty: a mistyped path to
            // another program's database must not get our tables.
            let foreign =
                sqlx::query("SELECT 1 FROM sqlite_master WHERE substr(name, 1, 7) <> ? LIMIT 1")
                    .bind("sqlite_")
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db)?
                    .is_some();
            if foreign {
                tx.rollback().await.map_err(db)?;
                return Err(StoreError::Db(
                    "the database is not empty and has no schema_meta table".to_owned(),
                ));
            }
            0
        };

        if current > SCHEMA_VERSION {
            tx.rollback().await.map_err(db)?;
            return Err(StoreError::SchemaTooNew {
                db: current,
                binary: SCHEMA_VERSION,
            });
        }
        if current == SCHEMA_VERSION {
            return tx.commit().await.map_err(db);
        }

        for (number, sql) in MIGRATIONS {
            if *number > current {
                sqlx::raw_sql(*sql).execute(&mut *tx).await.map_err(db)?;
            }
        }
        sqlx::query(
            "INSERT INTO schema_meta (id, version) VALUES (1, ?) \
             ON CONFLICT(id) DO UPDATE SET version = excluded.version",
        )
        .bind(SCHEMA_VERSION)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)
    }

    async fn begin(&self) -> Result<Box<dyn Tx + '_>, StoreError> {
        let tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        Ok(Box::new(SqliteTx { tx }))
    }

    async fn ping(&self) -> Result<(), StoreError> {
        sqlx::query("SELECT 1")
            .fetch_one(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    async fn instance(&self) -> Result<Option<InstanceInfo>, StoreError> {
        let Some(row) = sqlx::query("SELECT master_key_id FROM instance WHERE id = 1")
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?
        else {
            return Ok(None);
        };
        let master_key_id: String = col(&row, "master_key_id")?;
        let version = sqlx::query("SELECT version FROM schema_meta WHERE id = 1")
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?
            .ok_or_else(|| StoreError::Db("schema_meta has no version row".to_owned()))?;
        Ok(Some(InstanceInfo {
            master_key_id,
            schema_version: col(&version, "version")?,
        }))
    }

    async fn init_instance(&self, master_key_id: &str) -> Result<(), StoreError> {
        sqlx::query("INSERT INTO instance (id, master_key_id) VALUES (1, ?)")
            .bind(master_key_id.to_owned())
            .execute(&self.pool)
            .await
            .map_err(|e| from_sqlx(e, Some("instance already initialised")))?;
        Ok(())
    }

    async fn claim_jobs(
        &self,
        worker: &str,
        kinds: &[&str],
        max: u32,
        lease: Duration,
    ) -> Result<Vec<Job>, StoreError> {
        check_names(worker, kinds)?;
        if kinds.is_empty() || max == 0 {
            return Ok(Vec::new());
        }
        check_lease(lease)?;
        let kinds_json = json_to_text(&kinds)?;

        // BEGIN IMMEDIATE takes the single write lock first, so two
        // claimers run one after the other and never pick the same job.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        // One clock for every process: SQLite is one file on one machine.
        // Read once the lock is held, so that waiting for the lock does not
        // shorten the lease.
        let now = OffsetDateTime::now_utc();
        let now_text = ts_to_text(now)?;
        let until = ts_to_text(add_duration(now, lease)?)?;
        sqlx::query(
            "UPDATE job SET status = 'failed', locked_by = NULL, locked_until = NULL, \
             last_error = ? \
             WHERE status = 'running' AND locked_until <= ? AND attempts >= max_attempts",
        )
        .bind(LEASE_EXPIRED_ERROR)
        .bind(now_text.clone())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let rows = sqlx::query(concat!(
            "UPDATE job SET status = 'running', locked_by = ?, locked_until = ?, \
             attempts = attempts + 1 \
             WHERE id IN (SELECT id FROM job \
                 WHERE kind IN (SELECT value FROM json_each(?)) \
                 AND ((status = 'queued' AND run_at <= ?) \
                      OR (status = 'running' AND locked_until <= ? \
                          AND attempts < max_attempts AND locked_by <> ?)) \
                 ORDER BY run_at, id LIMIT ?) \
             RETURNING ",
            job_columns!()
        ))
        .bind(worker.to_owned())
        .bind(until)
        .bind(kinds_json)
        .bind(now_text.clone())
        .bind(now_text)
        .bind(worker.to_owned())
        .bind(i64::from(max))
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;

        let mut claimed = rows
            .iter()
            .map(job_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        claimed.sort_by_key(|j| (j.run_at, j.id));
        Ok(claimed)
    }

    async fn heartbeat(&self, id: JobId, worker: &str, lease: Duration) -> Result<(), StoreError> {
        check_names(worker, &[])?;
        check_lease(lease)?;
        // The clock is read once the write lock is held, as in claim_jobs.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let until = ts_to_text(add_duration(OffsetDateTime::now_utc(), lease)?)?;
        let done = sqlx::query(
            "UPDATE job SET locked_until = ? \
             WHERE id = ? AND status = 'running' AND locked_by = ?",
        )
        .bind(until)
        .bind(id.to_string())
        .bind(worker.to_owned())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        if done.rows_affected() == 0 {
            return Err(self.not_held(id).await);
        }
        Ok(())
    }

    async fn complete_job(&self, id: JobId, worker: &str) -> Result<(), StoreError> {
        check_names(worker, &[])?;
        let done = sqlx::query(
            "UPDATE job SET status = 'done', locked_by = NULL, locked_until = NULL \
             WHERE id = ? AND status = 'running' AND locked_by = ?",
        )
        .bind(id.to_string())
        .bind(worker.to_owned())
        .execute(&self.pool)
        .await
        .map_err(db)?;
        if done.rows_affected() == 0 {
            return Err(self.not_held(id).await);
        }
        Ok(())
    }

    async fn fail_job(
        &self,
        id: JobId,
        worker: &str,
        error: &str,
        permanent: bool,
    ) -> Result<(), StoreError> {
        check_names(worker, &[])?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let now = OffsetDateTime::now_utc();
        let Some(row) = sqlx::query(
            "SELECT attempts, max_attempts FROM job \
             WHERE id = ? AND status = 'running' AND locked_by = ?",
        )
        .bind(id.to_string())
        .bind(worker.to_owned())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        else {
            tx.rollback().await.map_err(db)?;
            return Err(self.not_held(id).await);
        };
        let attempts = count_from_db(col(&row, "attempts")?, "job attempts")?;
        let max_attempts = count_from_db(col(&row, "max_attempts")?, "job max_attempts")?;
        let error = clean_error(error);
        match retry_after_failure(attempts, max_attempts, permanent) {
            Some(wait) => {
                sqlx::query(
                    "UPDATE job SET status = 'queued', locked_by = NULL, locked_until = NULL, \
                     run_at = ?, last_error = ? WHERE id = ?",
                )
                .bind(ts_to_text(add_duration(now, wait)?)?)
                .bind(error)
                .bind(id.to_string())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
            None => {
                sqlx::query(
                    "UPDATE job SET status = 'failed', locked_by = NULL, locked_until = NULL, \
                     last_error = ? WHERE id = ?",
                )
                .bind(error)
                .bind(id.to_string())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
        }
        tx.commit().await.map_err(db)
    }

    async fn get_job(&self, id: JobId) -> Result<Option<Job>, StoreError> {
        let row = sqlx::query(concat!("SELECT ", job_columns!(), " FROM job WHERE id = ?"))
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?;
        row.as_ref().map(job_from_row).transpose()
    }

    #[cfg(feature = "storetest")]
    async fn force_schema_version(&self, version: i64) -> Result<(), StoreError> {
        let done = sqlx::query("UPDATE schema_meta SET version = ? WHERE id = 1")
            .bind(version)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        if done.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    #[cfg(feature = "storetest")]
    async fn force_job_run_at(&self, id: JobId, run_at: OffsetDateTime) -> Result<(), StoreError> {
        let done = sqlx::query("UPDATE job SET run_at = ? WHERE id = ?")
            .bind(ts_to_text(run_at)?)
            .bind(id.to_string())
            .execute(&self.pool)
            .await
            .map_err(db)?;
        if done.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }
}

/// A write transaction on the SQLite store.
struct SqliteTx {
    tx: Transaction<'static, Sqlite>,
}

#[async_trait]
impl Tx for SqliteTx {
    async fn upsert_account(&mut self, account: &Account) -> Result<(), StoreError> {
        // The JSON text of a `WrappedKey` is deterministic (struct field
        // order), so text equality is key equality.
        let done = sqlx::query(
            "INSERT INTO account (id, name, wrapped_key, settings, created_at) \
             VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, settings = excluded.settings \
             WHERE account.wrapped_key = excluded.wrapped_key",
        )
        .bind(account.id.to_string())
        .bind(account.name.clone())
        .bind(json_to_text(&account.wrapped_key)?)
        .bind(json_to_text(&account.settings)?)
        .bind(ts_to_text(account.created_at)?)
        .execute(&mut *self.tx)
        .await
        .map_err(db)?;
        if done.rows_affected() == 0 {
            return Err(StoreError::Conflict(
                "account key cannot be replaced".to_owned(),
            ));
        }
        Ok(())
    }

    async fn get_account(&mut self, id: AccountId) -> Result<Option<Account>, StoreError> {
        let row = sqlx::query(
            "SELECT id, name, wrapped_key, settings, created_at FROM account WHERE id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(db)?;
        row.as_ref().map(account_from_row).transpose()
    }

    async fn upsert_user(&mut self, user: &User) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO app_user \
             (id, email, email_lower, name, password_hash, status, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET email = excluded.email, \
             email_lower = excluded.email_lower, name = excluded.name, \
             password_hash = excluded.password_hash, status = excluded.status, \
             created_at = excluded.created_at",
        )
        .bind(user.id.to_string())
        .bind(user.email.clone())
        .bind(user.email.to_lowercase())
        .bind(user.name.clone())
        .bind(user.password_hash.as_ref().map(|h| h.expose().to_owned()))
        .bind(status_to_text(user.status))
        .bind(ts_to_text(user.created_at)?)
        .execute(&mut *self.tx)
        .await
        .map_err(|e| from_sqlx(e, Some("email already in use")))?;
        Ok(())
    }

    async fn get_user(&mut self, id: UserId) -> Result<Option<User>, StoreError> {
        let row = sqlx::query(
            "SELECT id, email, name, password_hash, status, created_at \
             FROM app_user WHERE id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(db)?;
        row.as_ref().map(user_from_row).transpose()
    }

    async fn find_user_by_email(&mut self, email: &str) -> Result<Option<User>, StoreError> {
        let row = sqlx::query(
            "SELECT id, email, name, password_hash, status, created_at \
             FROM app_user WHERE email_lower = ?",
        )
        .bind(email.to_lowercase())
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(db)?;
        row.as_ref().map(user_from_row).transpose()
    }

    async fn upsert_membership(&mut self, membership: &Membership) -> Result<(), StoreError> {
        if membership.is_default {
            sqlx::query(
                "UPDATE membership SET is_default = 0 \
                 WHERE user_id = ? AND account_id <> ? AND is_default = 1",
            )
            .bind(membership.user_id.to_string())
            .bind(membership.account_id.to_string())
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        }
        sqlx::query(
            "INSERT INTO membership (user_id, account_id, is_default, role) \
             VALUES (?, ?, ?, ?) \
             ON CONFLICT(user_id, account_id) DO UPDATE SET \
             is_default = excluded.is_default, role = excluded.role",
        )
        .bind(membership.user_id.to_string())
        .bind(membership.account_id.to_string())
        .bind(i64::from(membership.is_default))
        .bind(role_to_text(membership.role))
        .execute(&mut *self.tx)
        .await
        .map_err(db)?;
        Ok(())
    }

    async fn memberships_for_user(&mut self, user: UserId) -> Result<Vec<Membership>, StoreError> {
        let rows = sqlx::query(
            "SELECT m.user_id AS user_id, m.account_id AS account_id, \
             m.is_default AS is_default, m.role AS role \
             FROM membership m JOIN account a ON a.id = m.account_id \
             WHERE m.user_id = ? \
             ORDER BY m.is_default DESC, a.name, a.id",
        )
        .bind(user.to_string())
        .fetch_all(&mut *self.tx)
        .await
        .map_err(db)?;
        rows.iter().map(membership_from_row).collect()
    }

    async fn insert_blob_meta(&mut self, meta: &BlobMeta) -> Result<(), StoreError> {
        let size = i64::try_from(meta.size)
            .map_err(|_| StoreError::Db("blob size out of range".to_owned()))?;
        sqlx::query(
            "INSERT INTO blob \
             (id, account_id, sha256, size, content_type, wrapped_dek, storage_key, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(meta.id.to_string())
        .bind(meta.account_id.to_string())
        .bind(meta.sha256.to_vec())
        .bind(size)
        .bind(meta.content_type.clone())
        .bind(json_to_text(&meta.wrapped_dek)?)
        .bind(meta.storage_key.clone())
        .bind(ts_to_text(meta.created_at)?)
        .execute(&mut *self.tx)
        .await
        .map_err(|e| from_sqlx(e, Some("blob already exists")))?;
        Ok(())
    }

    async fn get_blob_meta(
        &mut self,
        account: AccountId,
        blob: BlobId,
    ) -> Result<Option<BlobMeta>, StoreError> {
        let row = sqlx::query(
            "SELECT id, account_id, sha256, size, content_type, wrapped_dek, storage_key, \
             created_at FROM blob WHERE account_id = ? AND id = ?",
        )
        .bind(account.to_string())
        .bind(blob.to_string())
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(db)?;
        row.as_ref().map(blob_from_row).transpose()
    }

    async fn enqueue_job(&mut self, job: NewJob) -> Result<JobId, StoreError> {
        check_new_job(&job)?;
        let now = OffsetDateTime::now_utc();
        let id = JobId::new();
        // The partial index `job_dedupe` is the conflict target: only a
        // queued or running job with the same key stops the insert. The
        // transaction holds SQLite's write lock, so that job is still
        // there for the select.
        let done = sqlx::query(
            "INSERT INTO job (id, kind, payload, status, attempts, max_attempts, run_at, \
             dedupe_key, created_at) VALUES (?, ?, ?, 'queued', 0, ?, ?, ?, ?) \
             ON CONFLICT (dedupe_key) WHERE status IN ('queued', 'running') DO NOTHING",
        )
        .bind(id.to_string())
        .bind(job.kind)
        .bind(json_to_text(&job.payload)?)
        .bind(i64::from(job.max_attempts))
        .bind(ts_to_text(job.run_at.unwrap_or(now))?)
        .bind(job.dedupe_key.clone())
        .bind(ts_to_text(now)?)
        .execute(&mut *self.tx)
        .await
        .map_err(db)?;
        if done.rows_affected() == 1 {
            return Ok(id);
        }
        let row = sqlx::query(
            "SELECT id FROM job WHERE dedupe_key = ? AND status IN ('queued', 'running')",
        )
        .bind(job.dedupe_key)
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(db)?
        .ok_or_else(|| StoreError::Db("job was neither inserted nor found".to_owned()))?;
        parse_id(&col::<String>(&row, "id")?, "job id")
    }

    async fn commit(self: Box<Self>) -> Result<(), StoreError> {
        self.tx.commit().await.map_err(db)
    }

    async fn rollback(self: Box<Self>) -> Result<(), StoreError> {
        self.tx.rollback().await.map_err(db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_ascend_from_one_to_schema_version() {
        for (expected, (number, _)) in (1..).zip(MIGRATIONS.iter()) {
            assert_eq!(*number, expected, "migration numbers must be 1, 2, 3, ...");
        }
        assert_eq!(MIGRATIONS.last().map(|(n, _)| *n), Some(SCHEMA_VERSION));
    }

    #[test]
    fn timestamp_text_is_fixed_width_and_sorts_in_time_order() {
        // 1_764_999_960 is a whole minute.
        let whole = OffsetDateTime::from_unix_timestamp(1_764_999_960).expect("timestamp");
        let half = OffsetDateTime::from_unix_timestamp_nanos(1_764_999_960_500_000_000)
            .expect("timestamp");
        let a = ts_to_text(whole).expect("text");
        let b = ts_to_text(half).expect("text");
        assert_eq!(a.len(), 27, "{a}");
        assert_eq!(b.len(), 27, "{b}");
        assert!(a.ends_with(":00.000000Z"), "{a}");
        assert!(b.ends_with(":00.500000Z"), "{b}");
        assert!(a < b);
        assert_eq!(ts_from_text(&a).expect("parse"), whole);
        assert_eq!(ts_from_text(&b).expect("parse"), half);
    }

    #[test]
    fn timestamp_text_truncates_to_the_microsecond() {
        let t = OffsetDateTime::from_unix_timestamp_nanos(1_765_000_000_123_456_789)
            .expect("timestamp");
        let text = ts_to_text(t).expect("text");
        assert!(text.ends_with(".123456Z"), "{text}");
    }
}
