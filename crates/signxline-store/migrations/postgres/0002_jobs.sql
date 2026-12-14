-- Schema 2: the durable job queue (Plan 1.1, Task 5), PostgreSQL version.
-- It has the table, columns, checks and indexes of the SQLite file of the
-- same number, in the same order, with native types (TIMESTAMPTZ, JSONB,
-- BIGINT) and ids, kinds and dedupe keys COLLATE "C".
-- Schema 1 created `job` with an id only, and no code of schema 1 writes
-- it, so it is empty: it is replaced, not altered, as on SQLite.

DROP TABLE job;

CREATE TABLE job (
    id TEXT COLLATE "C" PRIMARY KEY NOT NULL,
    kind TEXT COLLATE "C" NOT NULL,
    payload JSONB NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'done', 'failed')),
    attempts BIGINT NOT NULL CHECK (attempts >= 0),
    max_attempts BIGINT NOT NULL CHECK (max_attempts >= 1),
    run_at TIMESTAMPTZ NOT NULL,
    locked_by TEXT,
    locked_until TIMESTAMPTZ,
    last_error TEXT,
    dedupe_key TEXT COLLATE "C",
    created_at TIMESTAMPTZ NOT NULL,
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
