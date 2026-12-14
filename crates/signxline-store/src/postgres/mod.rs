//! The PostgreSQL driver: one schema of one database, shared through a pool.

use std::str::FromStr;

use async_trait::async_trait;
use serde::de::DeserializeOwned;
use signxline_core::{AccountId, BlobId, Secret, UserId};
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions, PgRow};
use sqlx::types::Json;
use sqlx::{Decode, Postgres, Row, Transaction, Type};
use time::OffsetDateTime;

use crate::convert::{
    corrupt, parse_id, role_from_text, role_to_text, status_from_text, status_to_text,
    ts_utc_micros,
};
use crate::error::from_sqlx_pg;
use crate::{
    Account, BlobMeta, Driver, InstanceInfo, Membership, SCHEMA_VERSION, Store, StoreError, Tx,
    User,
};

/// The embedded migrations, by number, in order.
const MIGRATIONS: &[(i64, &str)] = &[(
    1,
    include_str!("../../migrations/postgres/0001_foundation.sql"),
)];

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
    /// `options=-c%20search_path%3D<schema>`. This build has no TLS
    /// support: `sslmode=require` or stricter fails, and the default
    /// `sslmode=prefer` connects without TLS. It does not migrate.
    pub async fn open(url: &str) -> Result<PgStore, StoreError> {
        let options = PgConnectOptions::from_str(url)
            .map_err(|_| StoreError::Db("invalid PostgreSQL URL".to_owned()))?;
        let pool = PgPoolOptions::new()
            .connect_with(options)
            .await
            .map_err(db)?;
        Ok(PgStore { pool })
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
}
