-- Schema 2: the durable job queue (Plan 1.1, Task 5).
-- Schema 1 created `job` with an id only, and no code of schema 1 writes
-- it, so it is empty: it is replaced, not altered (SQLite cannot add
-- NOT NULL columns without defaults or table checks to a table).
-- Timestamps are fixed-width RFC 3339 UTC TEXT, so text order is time
-- order. The payload is JSON TEXT.

DROP TABLE job;

CREATE TABLE job (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'done', 'failed')),
    attempts INTEGER NOT NULL CHECK (attempts >= 0),
    max_attempts INTEGER NOT NULL CHECK (max_attempts >= 1),
    run_at TEXT NOT NULL,
    locked_by TEXT,
    locked_until TEXT,
    last_error TEXT,
    dedupe_key TEXT,
    created_at TEXT NOT NULL,
    -- A job is running exactly when a worker holds it under a lease.
    CHECK ((status = 'running') = (locked_by IS NOT NULL)),
    CHECK ((locked_by IS NULL) = (locked_until IS NULL))
);

-- At most one queued or running job per dedupe key.
CREATE UNIQUE INDEX job_dedupe ON job (dedupe_key) WHERE status IN ('queued', 'running');
-- What claim_jobs looks for: queued jobs that are due, running jobs whose
-- lease ran out.
CREATE INDEX job_due ON job (run_at) WHERE status = 'queued';
CREATE INDEX job_lease ON job (locked_until) WHERE status = 'running';
