//! The PostgreSQL driver: one schema of one database, shared through a pool.

use std::ffi::OsStr;
use std::str::FromStr;
use std::time::Duration;

use async_trait::async_trait;
use serde::de::DeserializeOwned;
use signxline_core::{AccountId, BlobId, JobId, Secret, UserId};
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions, PgRow, PgSslMode};
use sqlx::types::Json;
use sqlx::{Decode, Postgres, Row, Transaction, Type};
use time::OffsetDateTime;

use crate::convert::{
    corrupt, parse_id, role_from_text, role_to_text, status_from_text, status_to_text,
    ts_utc_micros,
};
use crate::error::from_sqlx_pg;
use crate::jobs::{
    self, LEASE_EXPIRED_ERROR, check_lease, check_names, check_new_job, clean_error, count_from_db,
    duration_micros, retry_after_failure,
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
        include_str!("../../migrations/postgres/0001_foundation.sql"),
    ),
    (2, include_str!("../../migrations/postgres/0002_jobs.sql")),
];

/// The key of the transaction-scoped advisory lock that `migrate` holds, so
/// that processes migrating the same database at once run one after the
/// other. Any fixed value does; this one is the ASCII bytes of "sxlmigrt".
const MIGRATE_LOCK: i64 = 0x7378_6c6d_6967_7274;

/// A [`Store`] on one schema of a PostgreSQL database.
pub struct PgStore {
    pool: PgPool,
}

impl PgStore {
    /// Connects to the database at `url`, of the form
    /// `postgres://user:password@host:port/database` (`postgresql:` works
    /// too). The tables live in the connection's current schema; a schema
    /// other than the default is chosen with the URL parameter
    /// `options=-c search_path=<schema>`, percent-encoded as
    /// `options=-c%20search_path%3D<schema>`. TLS is rustls with the
    /// system's trust store; the URL parameter `sslmode` chooses how it
    /// is used:
    /// - `disable` and `allow` connect in plaintext only (sqlx does not
    ///   implement `allow`'s fallback to TLS);
    /// - `prefer` takes TLS when the server offers it and connects in
    ///   plaintext otherwise;
    /// - `require` refuses plaintext but checks no certificate, also when
    ///   `sslrootcert` is given;
    /// - `verify-ca` also checks that the certificate chains to a trusted
    ///   CA, and `verify-full` also checks the host name. For these two,
    ///   `sslrootcert=<file>` adds a CA to the trust store.
    ///
    /// Use `verify-full` for a database that is not on the same host.
    /// Without `sslmode` in the URL, the environment variable `PGSSLMODE`
    /// decides, and without it `prefer`; a `PGSSLMODE` that is set but is
    /// not one of the six modes above (or not UTF-8) is refused rather than
    /// taken as `prefer`.
    /// The URL parameter is the reliable place to set it. It does not
    /// migrate.
    ///
    /// # Errors
    /// [`StoreError::Db`] if the URL is invalid, `PGSSLMODE` is invalid, or
    /// the connection fails.
    pub async fn open(url: &str) -> Result<PgStore, StoreError> {
        check_pgsslmode(std::env::var_os("PGSSLMODE").as_deref())?;
        let options = PgConnectOptions::from_str(url)
            .map_err(|_| StoreError::Db("invalid PostgreSQL URL".to_owned()))?;
        let pool = PgPoolOptions::new()
            .connect_with(options)
            .await
            .map_err(db)?;
        Ok(PgStore { pool })
    }
}

/// Refuses a `PGSSLMODE` that is set but names no mode: sqlx would take
/// `prefer` instead, which falls back to plaintext.
fn check_pgsslmode(value: Option<&OsStr>) -> Result<(), StoreError> {
    match value {
        Some(v) if v.to_str().is_none_or(|v| v.parse::<PgSslMode>().is_err()) => Err(
            StoreError::Db("PGSSLMODE is set but is not a valid sslmode".to_owned()),
        ),
        _ => Ok(()),
    }
}

/// Maps an error that has no conflict description.
fn db(err: sqlx::Error) -> StoreError {
    from_sqlx_pg(err, None)
}

/// Reads one column, mapping a failure to a safe [`StoreError`].
fn col<'r, T>(row: &'r PgRow, name: &str) -> Result<T, StoreError>
where
    T: Decode<'r, Postgres> + Type<Postgres>,
{
    row.try_get::<T, _>(name).map_err(db)
}

/// Reads a JSONB column and decodes it as `T`.
fn json_col<T: DeserializeOwned>(row: &PgRow, name: &str, what: &str) -> Result<T, StoreError> {
    let value: serde_json::Value = col(row, name)?;
    serde_json::from_value(value).map_err(|_| corrupt(what))
}

fn account_from_row(row: &PgRow) -> Result<Account, StoreError> {
    Ok(Account {
        id: parse_id(&col::<String>(row, "id")?, "account id")?,
        name: col(row, "name")?,
        wrapped_key: json_col(row, "wrapped_key", "wrapped key")?,
        settings: json_col(row, "settings", "settings")?,
        created_at: col::<OffsetDateTime>(row, "created_at")?,
    })
}

fn user_from_row(row: &PgRow) -> Result<User, StoreError> {
    Ok(User {
        id: parse_id(&col::<String>(row, "id")?, "user id")?,
        email: col(row, "email")?,
        name: col(row, "name")?,
        password_hash: col::<Option<String>>(row, "password_hash")?.map(Secret),
        status: status_from_text(&col::<String>(row, "status")?)?,
        created_at: col::<OffsetDateTime>(row, "created_at")?,
    })
}

fn membership_from_row(row: &PgRow) -> Result<Membership, StoreError> {
    Ok(Membership {
        user_id: parse_id(&col::<String>(row, "user_id")?, "user id")?,
        account_id: parse_id(&col::<String>(row, "account_id")?, "account id")?,
        is_default: col::<bool>(row, "is_default")?,
        role: role_from_text(&col::<String>(row, "role")?)?,
    })
}

fn blob_from_row(row: &PgRow) -> Result<BlobMeta, StoreError> {
    let sha256: Vec<u8> = col(row, "sha256")?;
    let size: i64 = col(row, "size")?;
    Ok(BlobMeta {
        id: parse_id(&col::<String>(row, "id")?, "blob id")?,
        account_id: parse_id(&col::<String>(row, "account_id")?, "account id")?,
        sha256: <[u8; 32]>::try_from(sha256.as_slice()).map_err(|_| corrupt("sha256"))?,
        size: u64::try_from(size).map_err(|_| corrupt("blob size"))?,
        content_type: col(row, "content_type")?,
        wrapped_dek: json_col(row, "wrapped_dek", "wrapped key")?,
        storage_key: col(row, "storage_key")?,
        created_at: col::<OffsetDateTime>(row, "created_at")?,
    })
}

fn job_from_row(row: &PgRow) -> Result<Job, StoreError> {
    Ok(Job {
        id: parse_id(&col::<String>(row, "id")?, "job id")?,
        kind: col(row, "kind")?,
        payload: col(row, "payload")?,
        attempts: count_from_db(col(row, "attempts")?, "job attempts")?,
        max_attempts: count_from_db(col(row, "max_attempts")?, "job max_attempts")?,
        status: jobs::status_from_text(&col::<String>(row, "status")?)?,
        run_at: col::<OffsetDateTime>(row, "run_at")?,
        last_error: col(row, "last_error")?,
    })
}

impl PgStore {
    /// The error for a job that a worker does not hold: `NotFound` when
    /// there is no such job, `LeaseLost` otherwise.
    async fn not_held(&self, id: JobId) -> StoreError {
        match sqlx::query("SELECT 1 FROM job WHERE id = $1")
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
impl Store for PgStore {
    fn driver(&self) -> Driver {
        Driver::Postgres
    }

    async fn migrate(&self) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(db)?;

        // Held until the transaction ends: a second process waits here and
        // then finds the schema the first one committed.
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(MIGRATE_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(db)?;

        let has_meta = sqlx::query(
            "SELECT 1 FROM pg_catalog.pg_tables \
             WHERE schemaname = current_schema() AND tablename = $1",
        )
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
            // A schema without schema_meta must hold nothing of its own (no
            // table, view, materialized view, foreign table or sequence): a
            // mistyped URL to another program's database must not get our
            // tables. What an extension owns is let through, because an
            // extension such as PostGIS puts a table of its own into
            // `public` when it is installed.
            let foreign = sqlx::query(
                "SELECT 1 FROM pg_catalog.pg_class c \
                 JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = current_schema() \
                 AND c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S') \
                 AND NOT EXISTS ( \
                     SELECT 1 FROM pg_catalog.pg_depend d \
                     WHERE d.classid = 'pg_catalog.pg_class'::regclass \
                     AND d.objid = c.oid \
                     AND d.deptype = 'e') \
                 LIMIT 1",
            )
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
            "INSERT INTO schema_meta (id, version) VALUES (1, $1) \
             ON CONFLICT (id) DO UPDATE SET version = excluded.version",
        )
        .bind(SCHEMA_VERSION)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)
    }

    async fn begin(&self) -> Result<Box<dyn Tx + '_>, StoreError> {
        // PostgreSQL's default isolation, READ COMMITTED.
        let tx = self.pool.begin().await.map_err(db)?;
        Ok(Box::new(PgTx { tx }))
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
        sqlx::query("INSERT INTO instance (id, master_key_id) VALUES (1, $1)")
            .bind(master_key_id.to_owned())
            .execute(&self.pool)
            .await
            .map_err(|e| from_sqlx_pg(e, Some("instance already initialised")))?;
        Ok(())
    }

    // Times come from the database's clock (`now()`), the one clock that
    // every worker process shares.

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
        let lease = duration_micros(lease)?;
        let kinds: Vec<String> = kinds.iter().map(|k| (*k).to_owned()).collect();

        // SKIP LOCKED skips a row that another claimer is taking, and READ
        // COMMITTED checks the WHERE again on the newest version of each
        // row it locks, so no job is handed out twice.
        sqlx::query(
            "UPDATE job SET status = 'failed', locked_by = NULL, locked_until = NULL, \
             last_error = $1 \
             WHERE id IN (SELECT id FROM job \
                 WHERE status = 'running' AND locked_until <= now() \
                 AND attempts >= max_attempts \
                 FOR UPDATE SKIP LOCKED)",
        )
        .bind(LEASE_EXPIRED_ERROR)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        let rows = sqlx::query(concat!(
            "WITH picked AS (SELECT id FROM job \
                 WHERE kind = ANY($3) \
                 AND ((status = 'queued' AND run_at <= now()) \
                      OR (status = 'running' AND locked_until <= now() \
                          AND attempts < max_attempts AND locked_by <> $1)) \
                 ORDER BY run_at, id LIMIT $4 \
                 FOR UPDATE SKIP LOCKED) \
             UPDATE job SET status = 'running', locked_by = $1, \
             locked_until = now() + $2::float8 * interval '1 microsecond', \
             attempts = attempts + 1 \
             FROM picked WHERE job.id = picked.id \
             RETURNING ",
            "job.id AS id, job.kind AS kind, job.payload AS payload, \
             job.attempts AS attempts, job.max_attempts AS max_attempts, \
             job.status AS status, job.run_at AS run_at, job.last_error AS last_error"
        ))
        .bind(worker.to_owned())
        .bind(lease)
        .bind(kinds)
        .bind(i64::from(max))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;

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
        let done = sqlx::query(
            "UPDATE job SET locked_until = now() + $3::float8 * interval '1 microsecond' \
             WHERE id = $1 AND status = 'running' AND locked_by = $2",
        )
        .bind(id.to_string())
        .bind(worker.to_owned())
        .bind(duration_micros(lease)?)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        if done.rows_affected() == 0 {
            return Err(self.not_held(id).await);
        }
        Ok(())
    }

    async fn complete_job(&self, id: JobId, worker: &str) -> Result<(), StoreError> {
        check_names(worker, &[])?;
        let done = sqlx::query(
            "UPDATE job SET status = 'done', locked_by = NULL, locked_until = NULL \
             WHERE id = $1 AND status = 'running' AND locked_by = $2",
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
        let mut tx = self.pool.begin().await.map_err(db)?;
        // The row lock keeps a claimer from taking the job between the
        // read and the update.
        let Some(row) = sqlx::query(
            "SELECT attempts, max_attempts FROM job \
             WHERE id = $1 AND status = 'running' AND locked_by = $2 FOR UPDATE",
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
                     run_at = now() + $2::float8 * interval '1 microsecond', last_error = $3 \
                     WHERE id = $1",
                )
                .bind(id.to_string())
                .bind(duration_micros(wait)?)
                .bind(error)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
            None => {
                sqlx::query(
                    "UPDATE job SET status = 'failed', locked_by = NULL, locked_until = NULL, \
                     last_error = $2 WHERE id = $1",
                )
                .bind(id.to_string())
                .bind(error)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
        }
        tx.commit().await.map_err(db)
    }

    async fn get_job(&self, id: JobId) -> Result<Option<Job>, StoreError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            job_columns!(),
            " FROM job WHERE id = $1"
        ))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.as_ref().map(job_from_row).transpose()
    }

    #[cfg(feature = "storetest")]
    async fn force_schema_version(&self, version: i64) -> Result<(), StoreError> {
        let done = sqlx::query("UPDATE schema_meta SET version = $1 WHERE id = 1")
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
        let done = sqlx::query("UPDATE job SET run_at = $1 WHERE id = $2")
            .bind(ts_utc_micros(run_at)?)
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

/// A write transaction on the PostgreSQL store. After a failed statement
/// PostgreSQL aborts the whole transaction; the caller rolls it back.
struct PgTx {
    tx: Transaction<'static, Postgres>,
}

#[async_trait]
impl Tx for PgTx {
    async fn upsert_account(&mut self, account: &Account) -> Result<(), StoreError> {
        // jsonb equality ignores key order and spacing, so comparing the
        // stored and the given `wrapped_key` is key equality.
        let done = sqlx::query(
            "INSERT INTO account (id, name, wrapped_key, settings, created_at) \
             VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, settings = excluded.settings \
             WHERE account.wrapped_key = excluded.wrapped_key",
        )
        .bind(account.id.to_string())
        .bind(account.name.clone())
        .bind(Json(&account.wrapped_key))
        .bind(Json(&account.settings))
        .bind(ts_utc_micros(account.created_at)?)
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
            "SELECT id, name, wrapped_key, settings, created_at FROM account WHERE id = $1",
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
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (id) DO UPDATE SET email = excluded.email, \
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
        .bind(ts_utc_micros(user.created_at)?)
        .execute(&mut *self.tx)
        .await
        .map_err(|e| from_sqlx_pg(e, Some("email already in use")))?;
        Ok(())
    }

    async fn get_user(&mut self, id: UserId) -> Result<Option<User>, StoreError> {
        let row = sqlx::query(
            "SELECT id, email, name, password_hash, status, created_at \
             FROM app_user WHERE id = $1",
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
             FROM app_user WHERE email_lower = $1",
        )
        .bind(email.to_lowercase())
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(db)?;
        row.as_ref().map(user_from_row).transpose()
    }

    async fn upsert_membership(&mut self, membership: &Membership) -> Result<(), StoreError> {
        // Every membership write locks the user's row first, so that the
        // writes of one user's memberships run one at a time, as on SQLite
        // with its single writer. Without the lock two transactions would
        // not see each other's new default, and the second would fail on
        // `membership_one_default`; taken only for a new default, it could
        // deadlock with a transaction that already holds a membership row.
        sqlx::query("SELECT 1 FROM app_user WHERE id = $1 FOR NO KEY UPDATE")
            .bind(membership.user_id.to_string())
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        if membership.is_default {
            sqlx::query(
                "UPDATE membership SET is_default = FALSE \
                 WHERE user_id = $1 AND account_id <> $2 AND is_default",
            )
            .bind(membership.user_id.to_string())
            .bind(membership.account_id.to_string())
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        }
        sqlx::query(
            "INSERT INTO membership (user_id, account_id, is_default, role) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (user_id, account_id) DO UPDATE SET \
             is_default = excluded.is_default, role = excluded.role",
        )
        .bind(membership.user_id.to_string())
        .bind(membership.account_id.to_string())
        .bind(membership.is_default)
        .bind(role_to_text(membership.role))
        .execute(&mut *self.tx)
        .await
        .map_err(db)?;
        Ok(())
    }

    async fn memberships_for_user(&mut self, user: UserId) -> Result<Vec<Membership>, StoreError> {
        // `account.name` and `account.id` are COLLATE "C": byte order.
        let rows = sqlx::query(
            "SELECT m.user_id AS user_id, m.account_id AS account_id, \
             m.is_default AS is_default, m.role AS role \
             FROM membership m JOIN account a ON a.id = m.account_id \
             WHERE m.user_id = $1 \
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
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(meta.id.to_string())
        .bind(meta.account_id.to_string())
        .bind(meta.sha256.as_slice())
        .bind(size)
        .bind(meta.content_type.clone())
        .bind(Json(&meta.wrapped_dek))
        .bind(meta.storage_key.clone())
        .bind(ts_utc_micros(meta.created_at)?)
        .execute(&mut *self.tx)
        .await
        .map_err(|e| from_sqlx_pg(e, Some("blob already exists")))?;
        Ok(())
    }

    async fn get_blob_meta(
        &mut self,
        account: AccountId,
        blob: BlobId,
    ) -> Result<Option<BlobMeta>, StoreError> {
        let row = sqlx::query(
            "SELECT id, account_id, sha256, size, content_type, wrapped_dek, storage_key, \
             created_at FROM blob WHERE account_id = $1 AND id = $2",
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
        let run_at = job.run_at.map(ts_utc_micros).transpose()?;
        // The partial index `job_dedupe` is the conflict target: only a
        // queued or running job with the same key stops the insert. If
        // another transaction holds such a job uncommitted, the insert
        // waits for it. The job it then finds can end before the select
        // sees it, so the pair is tried a few times.
        for _ in 0..3 {
            let id = JobId::new();
            let done = sqlx::query(
                "INSERT INTO job (id, kind, payload, status, attempts, max_attempts, run_at, \
                 dedupe_key, created_at) \
                 VALUES ($1, $2, $3, 'queued', 0, $4, COALESCE($5, now()), $6, now()) \
                 ON CONFLICT (dedupe_key) WHERE status IN ('queued', 'running') DO NOTHING",
            )
            .bind(id.to_string())
            .bind(job.kind.clone())
            .bind(Json(&job.payload))
            .bind(i64::from(job.max_attempts))
            .bind(run_at)
            .bind(job.dedupe_key.clone())
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
            if done.rows_affected() == 1 {
                return Ok(id);
            }
            if let Some(row) = sqlx::query(
                "SELECT id FROM job WHERE dedupe_key = $1 AND status IN ('queued', 'running')",
            )
            .bind(job.dedupe_key.clone())
            .fetch_optional(&mut *self.tx)
            .await
            .map_err(db)?
            {
                return parse_id(&col::<String>(&row, "id")?, "job id");
            }
        }
        Err(StoreError::Conflict(
            "the job with this dedupe key kept changing; try again".to_owned(),
        ))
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
    fn an_invalid_pgsslmode_is_refused() {
        assert_eq!(check_pgsslmode(None), Ok(()));
        for ok in ["disable", "allow", "prefer", "require", "verify-ca"] {
            assert_eq!(check_pgsslmode(Some(OsStr::new(ok))), Ok(()), "{ok}");
        }
        for ok in ["verify-full", "VERIFY-FULL"] {
            assert_eq!(check_pgsslmode(Some(OsStr::new(ok))), Ok(()), "{ok}");
        }
        for bad in ["verify_full", "", "strict"] {
            assert!(
                matches!(
                    check_pgsslmode(Some(OsStr::new(bad))),
                    Err(StoreError::Db(_))
                ),
                "{bad}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_pgsslmode_that_is_not_utf8_is_refused() {
        use std::os::unix::ffi::OsStrExt;

        assert!(matches!(
            check_pgsslmode(Some(OsStr::from_bytes(b"prefer\xff"))),
            Err(StoreError::Db(_))
        ));
    }
}
