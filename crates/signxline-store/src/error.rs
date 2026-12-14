//! The error type of every store operation.

/// What went wrong in a store operation. The texts never hold the
/// connection URL. On SQLite they never hold a bound value either: its
/// messages name constraints, tables and columns, never values. PostgreSQL's
/// messages can quote a value, so its driver must not pass them through
/// unchanged.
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

/// Maps a sqlx error to a [`StoreError`]. A unique violation becomes
/// `Conflict(conflict)` when the caller passes a description. Only texts
/// that cannot hold the connection URL are kept: the database's own
/// message, a column name, an I/O error kind, or a fixed text. SQLite's
/// messages name constraints, tables and columns, never values. PostgreSQL's
/// messages can quote a value: its driver (Task 4) must not pass
/// `message()` through unchanged.
pub(crate) fn from_sqlx(err: sqlx::Error, conflict: Option<&'static str>) -> StoreError {
    use sqlx::Error as E;
    match err {
        E::Database(db) => {
            if let Some(description) = conflict
                && db.is_unique_violation()
            {
                return StoreError::Conflict(description.to_owned());
            }
            StoreError::Db(db.message().to_owned())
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
