-- Schema 1: the foundation tables (Plan 1.1, Task 4), PostgreSQL version.
-- It has the tables, columns, checks and indexes of the SQLite file of the
-- same number, in the same order. What differs:
-- * Native types where SQLite has only TEXT, INTEGER and BLOB: TIMESTAMPTZ
--   for timestamps, JSONB for wrapped keys and settings, BOOLEAN for flags,
--   BYTEA for hashes, BIGINT for versions and sizes.
-- * Ids, account names and lower-cased e-mail addresses are COLLATE "C", so
--   that they compare and sort by bytes, as SQLite does, whatever collation
--   the database was created with.
-- The names are not schema-qualified: the tables go to the connection's
-- current schema (the first schema of its search_path).

CREATE TABLE schema_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    version BIGINT NOT NULL
);

CREATE TABLE instance (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    master_key_id TEXT NOT NULL
);

CREATE TABLE account (
    id TEXT COLLATE "C" PRIMARY KEY NOT NULL,
    name TEXT COLLATE "C" NOT NULL,
    wrapped_key JSONB NOT NULL,
    settings JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

-- email_lower is filled by the driver with Rust's to_lowercase(), so that
-- SQLite and PostgreSQL agree on non-ASCII letters.
CREATE TABLE app_user (
    id TEXT COLLATE "C" PRIMARY KEY NOT NULL,
    email TEXT NOT NULL,
    email_lower TEXT COLLATE "C" NOT NULL UNIQUE,
    name TEXT NOT NULL,
    password_hash TEXT,
    status TEXT NOT NULL CHECK (status IN ('active', 'disabled')),
    created_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE membership (
    user_id TEXT COLLATE "C" NOT NULL REFERENCES app_user (id),
    account_id TEXT COLLATE "C" NOT NULL REFERENCES account (id),
    is_default BOOLEAN NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('admin', 'sender')),
    PRIMARY KEY (user_id, account_id)
);

-- At most one default membership per user.
CREATE UNIQUE INDEX membership_one_default ON membership (user_id) WHERE is_default;
CREATE INDEX membership_account ON membership (account_id);

CREATE TABLE blob (
    id TEXT COLLATE "C" PRIMARY KEY NOT NULL,
    account_id TEXT COLLATE "C" NOT NULL REFERENCES account (id),
    sha256 BYTEA NOT NULL CHECK (octet_length(sha256) = 32),
    size BIGINT NOT NULL CHECK (size >= 0),
    content_type TEXT NOT NULL,
    wrapped_dek JSONB NOT NULL,
    storage_key TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX blob_account ON blob (account_id);

-- Task 5's migration 0002 adds the job columns.
CREATE TABLE job (
    id TEXT COLLATE "C" PRIMARY KEY
);
