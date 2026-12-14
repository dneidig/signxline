-- Schema 1: the foundation tables (Plan 1.1, Task 3).
-- Ids are lower-case hyphenated GUIDs as TEXT. Timestamps are RFC 3339 UTC
-- TEXT. Wrapped keys and settings are JSON TEXT. Booleans are INTEGER 0/1.

CREATE TABLE schema_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    version INTEGER NOT NULL
);

CREATE TABLE instance (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    master_key_id TEXT NOT NULL
);

CREATE TABLE account (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    wrapped_key TEXT NOT NULL,
    settings TEXT NOT NULL,
    created_at TEXT NOT NULL
);

-- email_lower is filled by the driver with Rust's to_lowercase(), so that
-- SQLite and PostgreSQL agree on non-ASCII letters.
CREATE TABLE app_user (
    id TEXT PRIMARY KEY NOT NULL,
    email TEXT NOT NULL,
    email_lower TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    password_hash TEXT,
    status TEXT NOT NULL CHECK (status IN ('active', 'disabled')),
    created_at TEXT NOT NULL
);

CREATE TABLE membership (
    user_id TEXT NOT NULL REFERENCES app_user (id),
    account_id TEXT NOT NULL REFERENCES account (id),
    is_default INTEGER NOT NULL CHECK (is_default IN (0, 1)),
    role TEXT NOT NULL CHECK (role IN ('admin', 'sender')),
    PRIMARY KEY (user_id, account_id)
);

-- At most one default membership per user.
CREATE UNIQUE INDEX membership_one_default ON membership (user_id) WHERE is_default = 1;
CREATE INDEX membership_account ON membership (account_id);

CREATE TABLE blob (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES account (id),
    sha256 BLOB NOT NULL CHECK (length(sha256) = 32),
    size INTEGER NOT NULL CHECK (size >= 0),
    content_type TEXT NOT NULL,
    wrapped_dek TEXT NOT NULL,
    storage_key TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX blob_account ON blob (account_id);

-- Task 5's migration 0002 adds the job columns.
CREATE TABLE job (
    id TEXT PRIMARY KEY NOT NULL
);
