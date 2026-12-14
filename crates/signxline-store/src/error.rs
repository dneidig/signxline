//! The error type of every store operation.

use sqlx::error::DatabaseError;

/// What went wrong in a store operation. The texts never hold the
/// connection URL. On SQLite they never hold a bound value either: its
/// messages name constraints, tables and columns, never values. PostgreSQL's
/// messages can quote a value, so the PostgreSQL driver keeps only the
/// error's SQLSTATE code and constraint name, never its message.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum StoreError {
    /// The row does not exist.
    #[error("not found")]
    NotFound,
    /// A uniqueness rule refused the write; the text says which one.
    #[error("conflict: {0}")]
    Conflict(String),
    /// The job lease was lost to another worker.
    #[error("job lease lost")]
    LeaseLost,
    /// The database was written by a newer binary.
    #[error("database schema version {db} is newer than this binary's version {binary}")]
    SchemaTooNew {
        /// The version recorded in the database.
        db: i64,
        /// The highest version this binary knows.
        binary: i64,
    },
    /// Any other database failure.
    #[error("database error: {0}")]
    Db(String),
}

/// Maps a sqlx error from the SQLite driver to a [`StoreError`]. A unique
/// violation becomes `Conflict(conflict)` when the caller passes a
/// description. Only texts that cannot hold the connection URL are kept:
/// the database's own message, a column name, an I/O error kind, or a fixed
/// text. SQLite's messages name constraints, tables and columns, never
/// values. The PostgreSQL driver uses [`from_sqlx_pg`] instead.
pub(crate) fn from_sqlx(err: sqlx::Error, conflict: Option<&'static str>) -> StoreError {
    map_sqlx(err, conflict, |db| db.message().to_owned())
}

/// Maps a sqlx error from the PostgreSQL driver to a [`StoreError`]. Like
/// [`from_sqlx`], except that a database error's text is built from its
/// SQLSTATE code and constraint name only: PostgreSQL's messages and details
/// can quote a bound value, so they are never passed on.
pub(crate) fn from_sqlx_pg(err: sqlx::Error, conflict: Option<&'static str>) -> StoreError {
    map_sqlx(err, conflict, pg_database_text)
}

/// The text of a PostgreSQL database error: code and constraint, nothing
/// else.
fn pg_database_text(db: &dyn DatabaseError) -> String {
    match (db.code(), db.constraint()) {
        (Some(code), Some(constraint)) => {
            format!("PostgreSQL error {code} on constraint {constraint}")
        }
        (Some(code), None) => format!("PostgreSQL error {code}"),
        (None, _) => "PostgreSQL error".to_owned(),
    }
}

/// The mapping both drivers share; `database_text` makes the text of a
/// database error that is not mapped to a conflict.
fn map_sqlx(
    err: sqlx::Error,
    conflict: Option<&'static str>,
    database_text: impl FnOnce(&dyn DatabaseError) -> String,
) -> StoreError {
    use sqlx::Error as E;
    match err {
        E::Database(db) => {
            if let Some(description) = conflict
                && db.is_unique_violation()
            {
                return StoreError::Conflict(description.to_owned());
            }
            StoreError::Db(database_text(&*db))
        }
        E::RowNotFound => StoreError::NotFound,
        E::Configuration(_) => StoreError::Db("invalid database configuration".to_owned()),
        E::Io(io) => StoreError::Db(format!("I/O error: {}", io.kind())),
        E::Tls(_) => StoreError::Db("TLS error".to_owned()),
        E::Protocol(_) => StoreError::Db("database protocol error".to_owned()),
        E::ColumnDecode { index, .. } => StoreError::Db(format!("could not decode column {index}")),
        E::ColumnNotFound(name) => StoreError::Db(format!("no column {name}")),
        E::PoolTimedOut => StoreError::Db("timed out waiting for a database connection".to_owned()),
        E::PoolClosed => StoreError::Db("the connection pool is closed".to_owned()),
        E::WorkerCrashed => StoreError::Db("the database worker crashed".to_owned()),
        _ => StoreError::Db("database error".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::error::Error as StdError;
    use std::fmt;

    use sqlx::error::ErrorKind;

    use super::*;

    /// A database error with fixed fields, standing in for PostgreSQL's.
    #[derive(Debug)]
    struct FakeDbError {
        code: &'static str,
        constraint: Option<&'static str>,
        kind: fn() -> ErrorKind,
    }

    const SECRET: &str = "secret-value-123";

    impl fmt::Display for FakeDbError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(SECRET)
        }
    }

    impl StdError for FakeDbError {}

    impl DatabaseError for FakeDbError {
        fn message(&self) -> &str {
            SECRET
        }

        fn code(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.code))
        }

        fn as_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
            self
        }

        fn constraint(&self) -> Option<&str> {
            self.constraint
        }

        fn kind(&self) -> ErrorKind {
            (self.kind)()
        }
    }

    fn database(fake: FakeDbError) -> sqlx::Error {
        sqlx::Error::Database(Box::new(fake))
    }

    #[test]
    fn pg_database_error_text_never_holds_the_message() {
        let fake = FakeDbError {
            code: "23514",
            constraint: Some("some_check"),
            kind: || ErrorKind::CheckViolation,
        };
        let got = from_sqlx_pg(database(fake), None);
        assert_eq!(
            got,
            StoreError::Db("PostgreSQL error 23514 on constraint some_check".to_owned())
        );
        assert!(!got.to_string().contains(SECRET), "{got}");
    }

    #[test]
    fn pg_unique_violation_maps_to_conflict() {
        let unique = || FakeDbError {
            code: "23505",
            constraint: Some("app_user_email_lower_key"),
            kind: || ErrorKind::UniqueViolation,
        };
        assert_eq!(
            from_sqlx_pg(database(unique()), Some("email already in use")),
            StoreError::Conflict("email already in use".to_owned())
        );
        let got = from_sqlx_pg(database(unique()), None);
        assert_eq!(
            got,
            StoreError::Db(
                "PostgreSQL error 23505 on constraint app_user_email_lower_key".to_owned()
            )
        );
        assert!(!got.to_string().contains(SECRET), "{got}");
    }
}
