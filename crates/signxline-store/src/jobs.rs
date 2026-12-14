//! The durable job queue: what a job is, and the rules both drivers share.
//!
//! Jobs run at least once: a handler must be idempotent. A worker claims
//! jobs for a lease, renews the lease with [`Store::heartbeat`] while it
//! works, and ends each job with [`Store::complete_job`] or
//! [`Store::fail_job`]. A job whose lease runs out is claimable again, so a
//! crashed worker's job is picked up by another one.
//!
//! [`Store::heartbeat`]: crate::Store::heartbeat
//! [`Store::complete_job`]: crate::Store::complete_job
//! [`Store::fail_job`]: crate::Store::fail_job

use std::time::Duration;

use signxline_core::JobId;
use time::OffsetDateTime;

use crate::StoreError;
use crate::convert::corrupt;

/// The attempts a job gets when [`NewJob::new`] makes it.
pub const DEFAULT_MAX_ATTEMPTS: u32 = 10;

/// The longest error text a job keeps; a longer one is cut at a character
/// boundary.
pub const MAX_ERROR_CHARS: usize = 2000;

/// The text a job keeps when its last lease ran out on its last attempt.
pub const LEASE_EXPIRED_ERROR: &str = "the lease expired on the last attempt";

/// A job to enqueue.
#[derive(Debug, Clone, PartialEq)]
pub struct NewJob {
    /// What the job does; workers claim jobs by kind.
    pub kind: String,
    /// The handler's input.
    pub payload: serde_json::Value,
    /// The earliest time the job may run; `None` means now.
    pub run_at: Option<OffsetDateTime>,
    /// How many times the job may be claimed; at least 1.
    pub max_attempts: u32,
    /// While a job with this key is queued or running, enqueueing another
    /// job with the same key inserts nothing and returns that job's id.
    pub dedupe_key: Option<String>,
}

impl NewJob {
    /// A job of this kind that may run now, with
    /// [`DEFAULT_MAX_ATTEMPTS`] attempts and no dedupe key.
    pub fn new(kind: impl Into<String>, payload: serde_json::Value) -> NewJob {
        NewJob {
            kind: kind.into(),
            payload,
            run_at: None,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            dedupe_key: None,
        }
    }
}

/// Where a job stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    /// Waiting for `run_at`, or for a worker.
    Queued,
    /// Held by a worker under a lease.
    Running,
    /// Completed.
    Done,
    /// Failed for good: permanently, or out of attempts.
    Failed,
}

/// A job as the store keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    /// The job's id.
    pub id: JobId,
    /// What the job does.
    pub kind: String,
    /// The handler's input.
    pub payload: serde_json::Value,
    /// How many times the job has been claimed.
    pub attempts: u32,
    /// How many times the job may be claimed.
    pub max_attempts: u32,
    /// Where the job stands.
    pub status: JobStatus,
    /// The earliest time the job may run (again).
    pub run_at: OffsetDateTime,
    /// The error of the last failed attempt, if any.
    pub last_error: Option<String>,
}

/// The job status a stored text names.
pub(crate) fn status_from_text(s: &str) -> Result<JobStatus, StoreError> {
    match s {
        "queued" => Ok(JobStatus::Queued),
        "running" => Ok(JobStatus::Running),
        "done" => Ok(JobStatus::Done),
        "failed" => Ok(JobStatus::Failed),
        _ => Err(corrupt("job status")),
    }
}

/// The wait before the next try after failed attempt `attempt` (1-based):
/// `min(5 s × 2^(attempt-1), 1 h)`. Attempt 0 counts as attempt 1.
pub fn retry_backoff(attempt: u32) -> Duration {
    const BASE_SECS: u64 = 5;
    const CAP_SECS: u64 = 3600;
    // 5 × 2^10 is already over the cap, so larger exponents need no
    // arithmetic (and cannot overflow).
    let exponent = attempt.saturating_sub(1).min(10);
    Duration::from_secs((BASE_SECS << exponent).min(CAP_SECS))
}

/// What a failed attempt leads to: another try after the wait, or `None`
/// for failed for good (`permanent`, or no attempts left).
pub(crate) fn retry_after_failure(
    attempts: u32,
    max_attempts: u32,
    permanent: bool,
) -> Option<Duration> {
    if permanent || attempts >= max_attempts {
        None
    } else {
        Some(retry_backoff(attempts))
    }
}

/// The shortest lease a worker may take or renew: a shorter one would run
/// out before the handler could renew it, and another worker would start
/// the same job.
pub const MIN_LEASE: Duration = Duration::from_secs(1);

/// Refuses a lease shorter than [`MIN_LEASE`].
pub(crate) fn check_lease(lease: Duration) -> Result<(), StoreError> {
    if lease < MIN_LEASE {
        return Err(StoreError::Db(
            "a job lease must be at least 1 s".to_owned(),
        ));
    }
    Ok(())
}

/// Refuses U+0000 in a worker name or a kind, which PostgreSQL cannot
/// compare or store, so that both drivers answer alike.
pub(crate) fn check_names(worker: &str, kinds: &[&str]) -> Result<(), StoreError> {
    if worker.contains('\0') || kinds.iter().any(|k| k.contains('\0')) {
        return Err(StoreError::Db(
            "a worker name or job kind must not hold U+0000".to_owned(),
        ));
    }
    Ok(())
}

/// Refuses a job that could never run, and texts that one driver would
/// store and the other refuse: PostgreSQL refuses U+0000 in text and JSON.
pub(crate) fn check_new_job(job: &NewJob) -> Result<(), StoreError> {
    if job.max_attempts == 0 {
        return Err(StoreError::Db("max_attempts must be at least 1".to_owned()));
    }
    let nul = |s: &str| s.contains('\0');
    if nul(&job.kind) || job.dedupe_key.as_deref().is_some_and(nul) || json_has_nul(&job.payload) {
        return Err(StoreError::Db("a job must not hold U+0000".to_owned()));
    }
    Ok(())
}

/// Whether any string or key in `value` holds U+0000.
fn json_has_nul(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(s) => s.contains('\0'),
        serde_json::Value::Array(items) => items.iter().any(json_has_nul),
        serde_json::Value::Object(map) => {
            map.iter().any(|(k, v)| k.contains('\0') || json_has_nul(v))
        }
        _ => false,
    }
}

/// The error text a job keeps: at most [`MAX_ERROR_CHARS`] characters, with
/// U+0000 (which PostgreSQL refuses in text) replaced by U+FFFD.
pub(crate) fn clean_error(error: &str) -> String {
    error
        .chars()
        .take(MAX_ERROR_CHARS)
        .map(|c| if c == '\0' { '\u{FFFD}' } else { c })
        .collect()
}

/// A lease or backoff as whole microseconds, for the database.
pub(crate) fn duration_micros(d: Duration) -> Result<i64, StoreError> {
    i64::try_from(d.as_micros()).map_err(|_| StoreError::Db("duration out of range".to_owned()))
}

/// `t + d`, refused when it leaves the range of a timestamp.
pub(crate) fn add_duration(t: OffsetDateTime, d: Duration) -> Result<OffsetDateTime, StoreError> {
    t.checked_add(
        time::Duration::try_from(d)
            .map_err(|_| StoreError::Db("duration out of range".to_owned()))?,
    )
    .ok_or_else(|| StoreError::Db("timestamp out of range".to_owned()))
}

/// A count column (attempts, max_attempts) as `u32`.
pub(crate) fn count_from_db(v: i64, what: &str) -> Result<u32, StoreError> {
    u32::try_from(v).map_err(|_| corrupt(what))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_from_five_seconds_up_to_an_hour() {
        let secs = |n| retry_backoff(n).as_secs();
        assert_eq!(secs(0), 5);
        assert_eq!(secs(1), 5);
        assert_eq!(secs(2), 10);
        assert_eq!(secs(3), 20);
        assert_eq!(secs(10), 2560);
        assert_eq!(secs(11), 3600);
        assert_eq!(secs(64), 3600);
        assert_eq!(secs(u32::MAX), 3600);
    }

    #[test]
    fn failure_retries_until_attempts_run_out() {
        assert_eq!(
            retry_after_failure(1, 10, false),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            retry_after_failure(3, 10, false),
            Some(Duration::from_secs(20))
        );
        assert_eq!(retry_after_failure(1, 10, true), None);
        assert_eq!(retry_after_failure(2, 2, false), None);
        assert_eq!(retry_after_failure(3, 2, false), None);
    }

    #[test]
    fn zero_attempts_refused() {
        let mut job = NewJob::new("send", serde_json::json!({}));
        assert_eq!(check_new_job(&job), Ok(()));
        job.max_attempts = 0;
        assert!(check_new_job(&job).is_err());
    }

    #[test]
    fn nul_refused_everywhere_in_a_job() {
        let ok = NewJob::new("send", serde_json::json!({ "a": ["b", 1] }));
        assert_eq!(check_new_job(&ok), Ok(()));
        let kind = NewJob::new("se\0nd", serde_json::json!({}));
        let key = NewJob {
            dedupe_key: Some("k\0".to_owned()),
            ..ok.clone()
        };
        let value = NewJob::new("send", serde_json::json!({ "a": ["b\0"] }));
        let name = NewJob::new("send", serde_json::json!({ "a\0": 1 }));
        for job in [kind, key, value, name] {
            assert!(check_new_job(&job).is_err(), "{job:?}");
        }
    }

    #[test]
    fn nul_refused_in_names() {
        assert_eq!(check_names("w1", &["a", "b"]), Ok(()));
        assert!(check_names("w\0x", &[]).is_err());
        assert!(check_names("w1", &["a", "b\0"]).is_err());
    }

    #[test]
    fn lease_floor() {
        assert_eq!(check_lease(MIN_LEASE), Ok(()));
        assert!(check_lease(Duration::from_millis(999)).is_err());
        assert!(check_lease(Duration::ZERO).is_err());
    }

    #[test]
    fn clean_error_cuts_and_replaces_nul() {
        assert_eq!(clean_error("a\0b"), "a\u{FFFD}b");
        let long = "é".repeat(MAX_ERROR_CHARS + 5);
        let cleaned = clean_error(&long);
        assert_eq!(cleaned.chars().count(), MAX_ERROR_CHARS);
    }

    #[test]
    fn status_texts_parse() {
        assert_eq!(status_from_text("queued"), Ok(JobStatus::Queued));
        assert_eq!(status_from_text("running"), Ok(JobStatus::Running));
        assert_eq!(status_from_text("done"), Ok(JobStatus::Done));
        assert_eq!(status_from_text("failed"), Ok(JobStatus::Failed));
        assert!(status_from_text("other").is_err());
    }

    #[test]
    fn new_job_defaults() {
        let job = NewJob::new("send", serde_json::json!({}));
        assert_eq!(job.max_attempts, DEFAULT_MAX_ATTEMPTS);
        assert_eq!(job.run_at, None);
        assert_eq!(job.dedupe_key, None);
    }
}
