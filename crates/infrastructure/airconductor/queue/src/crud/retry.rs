//! A failed task put back on the queue for the retry its policy declares.
//!
//! The queue row carries the task's `TaskPolicy` (`policy`) and how many of
//! its retries it has spent (`retry_attempt`). A retry is the same row going
//! `claimed -> queued` again, invisible until its backoff has passed
//! (`available_at`), so the backoff is a property of the row rather than a
//! sleep in whoever drives the run, and it survives a restart. Both writes are
//! fenced on the claim that failed, and the requeue also on the attempt it
//! read, so a stale execution can neither requeue a peer's claim nor spend
//! an attempt twice.

use std::time::Duration;

use agentic_core::delegation::{RetryPolicy, TaskPolicy};
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, FromQueryResult, Statement};

/// The retry state of a failed claim, read before deciding.
#[derive(Debug, Clone)]
pub struct RetryState {
    /// The row's declared retry policy, if it has one.
    pub retry: Option<RetryPolicy>,
    /// Retries already spent: the failed execution was attempt `spent + 1`.
    pub spent: u32,
}

impl RetryState {
    /// How many executions the task has had, the failed one included.
    pub fn attempts(&self) -> u32 {
        self.spent + 1
    }

    /// The backoff before the next attempt, or `None` when the failure is
    /// final: no policy, every retry spent, an error `retry_on` excludes, or
    /// an attempt that passed its execution limit and did not end when
    /// stopped. That last one may still be running, and a retry beside it
    /// would be two attempts at once, so no policy can ask for it.
    pub fn next_delay(&self, error: &str) -> Option<Duration> {
        if agentic_core::execution_limit::is_unstopped_timeout(error) {
            return None;
        }
        let retry = self.retry.as_ref()?;
        let matches =
            retry.retry_on.is_empty() || retry.retry_on.iter().any(|p| error.contains(p.as_str()));
        (self.spent < retry.max_retries && matches)
            .then(|| retry.backoff.delay_for_attempt(self.spent))
    }
}

/// The share of a backoff a retry may be late by: a tenth.
const JITTER_DIVISOR: u128 = 10;

/// The longest error text kept on the row for a retried attempt.
pub const MAX_LAST_ERROR_CHARS: usize = 2000;

/// `delay`, plus up to a tenth of it, picked by the task and the attempt.
///
/// Tasks that fail together (a provider outage, a database failover) carry
/// the same policy, so without this they all become claimable in the same
/// instant and fail together again. Never earlier than `delay`: the policy's
/// backoff is a floor its author declared, and only the excess is spread.
///
/// A hash, not a random number: the same attempt always waits the same time,
/// so a test can state it and a log line can be checked against the row.
pub fn jittered(delay: Duration, task_id: &str, attempt: u32) -> Duration {
    let span_ms = u64::try_from(delay.as_millis() / JITTER_DIVISOR).unwrap_or(u64::MAX);
    if span_ms == 0 {
        return delay;
    }
    // FNV-1a over the task id and the attempt.
    let hash = task_id
        .bytes()
        .chain(attempt.to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    delay + Duration::from_millis(hash % (span_ms + 1))
}

/// The failure a task reports once it will not be retried: unchanged after a
/// single attempt, and naming the attempt count after more than one.
pub fn final_failure_message(attempts: u32, error: &str) -> String {
    if attempts > 1 {
        format!("failed after {attempts} attempts: {error}")
    } else {
        error.to_string()
    }
}

/// Read the retry state of `task_id` as `claim_epoch` holds it. `None` when
/// that claim no longer holds the row.
pub async fn retry_state(
    db: &impl ConnectionTrait,
    task_id: &str,
    worker_id: &str,
    claim_epoch: Option<i64>,
) -> Result<Option<RetryState>, DbErr> {
    read_retry_state(db, task_id, Some(worker_id), claim_epoch).await
}

/// Read the retry state of `task_id` while `claim_epoch` holds it claimed,
/// whichever worker that is. For an executor that has the claim but not its
/// worker's id: the queue decides with [`RetryState::next_delay`] on the same
/// row, so an executor that asks it here cannot disagree with the queue about
/// whether a failure is its last. `None` when the row is not claimed by that
/// claim.
pub async fn claimed_retry_state(
    db: &impl ConnectionTrait,
    task_id: &str,
    claim_epoch: Option<i64>,
) -> Result<Option<RetryState>, DbErr> {
    read_retry_state(db, task_id, None, claim_epoch).await
}

async fn read_retry_state(
    db: &impl ConnectionTrait,
    task_id: &str,
    worker_id: Option<&str>,
    claim_epoch: Option<i64>,
) -> Result<Option<RetryState>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        policy: Option<serde_json::Value>,
        retry_attempt: i32,
    }
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT policy, retry_attempt FROM agentic_task_queue \
         WHERE task_id = $1 AND ($2::text IS NULL OR worker_id = $2) \
           AND queue_status = 'claimed' \
           AND ($3::bigint IS NULL OR claim_epoch = $3)",
        [task_id.into(), worker_id.into(), claim_epoch.into()],
    ))
    .one(db)
    .await?;
    Ok(row.map(|r| RetryState {
        retry: r
            .policy
            .and_then(|p| serde_json::from_value::<TaskPolicy>(p).ok())
            .and_then(|p| p.retry),
        spent: u32::try_from(r.retry_attempt).unwrap_or(0),
    }))
}

/// The failed attempt a retry replaces: the claim that ran it and the retry
/// count that claim read. The requeue lands only while both still describe
/// the row.
#[derive(Debug, Clone, Copy)]
pub struct FailedAttempt<'a> {
    pub task_id: &'a str,
    pub worker_id: &'a str,
    /// `None` for an unfenced claim (`NO_CLAIM`).
    pub claim_epoch: Option<i64>,
    /// Retries spent when the attempt started.
    pub spent: u32,
}

/// An error as `last_error` can hold it. Postgres `text` refuses a NUL byte,
/// and the text is whatever a function threw or a subprocess printed: bound
/// as it came, one NUL would fail the requeue and with it the retry the task
/// was owed.
fn storable_error(error: &str) -> std::borrow::Cow<'_, str> {
    if error.contains('\0') {
        std::borrow::Cow::Owned(error.replace('\0', "\u{FFFD}"))
    } else {
        std::borrow::Cow::Borrowed(error)
    }
}

/// Put a failed claim back as `queued`, claimable after `delay`, with one
/// more retry spent. `false` when the claim, or the attempt it read, no
/// longer holds the row — nothing was written.
///
/// A fresh attempt gets a fresh crash budget: `claim_count` restarts at 0, as
/// it does on every enqueue.
///
/// `error` is the failed attempt's, kept on the row (`last_error`, the first
/// [`MAX_LAST_ERROR_CHARS`] characters) so the attempt leaves more than a log
/// line: the transition trigger copies it into the task's history.
pub async fn requeue_failed_attempt(
    db: &impl ConnectionTrait,
    attempt: FailedAttempt<'_>,
    delay: Duration,
    error: &str,
) -> Result<bool, DbErr> {
    let res = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_task_queue \
             SET queue_status = 'queued', \
                 worker_id = NULL, \
                 claimed_at = NULL, \
                 last_heartbeat = NULL, \
                 claim_count = 0, \
                 retry_attempt = retry_attempt + 1, \
                 first_deferred_at = NULL, \
                 last_error = left($6, $7), \
                 available_at = now() + make_interval(secs => $5), \
                 updated_at = now() \
             WHERE task_id = $1 AND worker_id = $2 AND queue_status = 'claimed' \
               AND ($3::bigint IS NULL OR claim_epoch = $3) \
               AND retry_attempt = $4",
            [
                attempt.task_id.into(),
                attempt.worker_id.into(),
                attempt.claim_epoch.into(),
                (attempt.spent as i32).into(),
                delay.as_secs_f64().into(),
                storable_error(error).as_ref().into(),
                (MAX_LAST_ERROR_CHARS as i32).into(),
            ],
        ))
        .await?;
    Ok(res.rows_affected() == 1)
}

/// End a claim `failed`, keeping the failure's `error` on the row
/// (`last_error`, the first [`MAX_LAST_ERROR_CHARS`] characters), so a failed
/// task says why where an operator looks: an execution limit, a refused
/// start, whatever the executor reported. [`super::fail_queue_task`] with the
/// error: one statement, fenced like every terminal write.
pub async fn fail_queue_task_recording(
    db: &sea_orm::DatabaseConnection,
    task_id: &str,
    worker_id: &str,
    claim_epoch: Option<i64>,
    error: &str,
) -> Result<agentic_core::airconductor::TerminalWrite, DbErr> {
    use agentic_core::airconductor::TerminalWrite;
    let res = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_task_queue \
             SET queue_status = 'failed', last_error = left($4, $5), updated_at = now() \
             WHERE task_id = $1 AND worker_id = $2 \
               AND ($3::bigint IS NULL OR claim_epoch = $3) \
               AND queue_status IN ('queued', 'claimed')",
            [
                task_id.into(),
                worker_id.into(),
                claim_epoch.into(),
                storable_error(error).as_ref().into(),
                (MAX_LAST_ERROR_CHARS as i32).into(),
            ],
        ))
        .await?;
    if res.rows_affected() > 0 {
        return Ok(TerminalWrite::Stamped);
    }
    super::queue::classify_terminal_miss(db, task_id, worker_id, claim_epoch).await
}

/// Cancel `task_id` if it is waiting out a retry's backoff: `queued` with a
/// retry spent. `true` when it was — no execution exists to report the Stop,
/// so the caller must.
pub async fn cancel_waiting_retry(db: &impl ConnectionTrait, task_id: &str) -> Result<bool, DbErr> {
    let res = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_task_queue SET queue_status = 'cancelled', updated_at = now() \
             WHERE task_id = $1 AND queue_status = 'queued' AND retry_attempt > 0",
            [task_id.into()],
        ))
        .await?;
    Ok(res.rows_affected() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentic_core::delegation::BackoffStrategy;

    fn state(max_retries: u32, spent: u32, retry_on: &[&str]) -> RetryState {
        RetryState {
            retry: Some(RetryPolicy {
                max_retries,
                backoff: BackoffStrategy::Exponential {
                    initial_delay_ms: 1_000,
                    max_delay_ms: 3_000,
                },
                retry_on: retry_on.iter().map(|s| s.to_string()).collect(),
            }),
            spent,
        }
    }

    #[test]
    fn retries_until_spent_with_doubling_capped_backoff() {
        assert_eq!(
            state(3, 0, &[]).next_delay("x"),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            state(3, 1, &[]).next_delay("x"),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            state(3, 2, &[]).next_delay("x"),
            Some(Duration::from_secs(3))
        );
        assert_eq!(state(3, 3, &[]).next_delay("x"), None);
    }

    #[test]
    fn jitter_only_ever_adds_and_at_most_a_tenth() {
        let delay = Duration::from_secs(10);
        let mut seen = std::collections::BTreeSet::new();
        for task in 0..200 {
            let got = jittered(delay, &format!("run-{task}"), 0);
            assert!(got >= delay, "{got:?} is earlier than the declared backoff");
            assert!(got <= delay + Duration::from_secs(1), "{got:?}");
            seen.insert(got);
        }
        // Tasks that failed together no longer retry together.
        assert!(seen.len() > 100, "only {} distinct delays", seen.len());
    }

    #[test]
    fn jitter_is_stable_per_attempt_and_differs_between_attempts() {
        let delay = Duration::from_secs(60);
        assert_eq!(jittered(delay, "run-1", 2), jittered(delay, "run-1", 2));
        assert_ne!(jittered(delay, "run-1", 1), jittered(delay, "run-1", 2));
    }

    #[test]
    fn a_backoff_too_short_to_spread_is_left_alone() {
        let delay = Duration::from_millis(9);
        assert_eq!(jittered(delay, "run-1", 0), delay);
        assert_eq!(jittered(Duration::ZERO, "run-1", 0), Duration::ZERO);
    }

    #[test]
    fn no_policy_or_an_excluded_error_is_final() {
        let none = RetryState {
            retry: None,
            spent: 0,
        };
        assert_eq!(none.next_delay("x"), None);
        assert_eq!(state(3, 0, &["timeout"]).next_delay("refused"), None);
        assert!(
            state(3, 0, &["timeout"])
                .next_delay("read timeout")
                .is_some()
        );
    }

    /// A stopped timeout retries like any failure; one that did not stop is
    /// final whatever the policy, because its attempt may still be running.
    #[test]
    fn a_timeout_retries_only_when_its_attempt_ended() {
        use agentic_core::execution_limit::{timed_out, timed_out_still_running};
        let limit = Duration::from_secs(60);
        let all = state(3, 0, &[]);
        assert!(all.next_delay(&timed_out(limit)).is_some());
        let hung = timed_out_still_running(limit, Duration::from_secs(30));
        assert_eq!(all.next_delay(&hung), None);
        // Even a policy that asks for timeouts by name.
        assert_eq!(state(3, 0, &["timed out"]).next_delay(&hung), None);
        assert!(
            state(3, 0, &["timed out"])
                .next_delay(&timed_out(limit))
                .is_some()
        );
    }

    #[test]
    fn the_final_message_names_the_count_only_after_a_retry() {
        assert_eq!(final_failure_message(1, "boom"), "boom");
        assert_eq!(
            final_failure_message(3, "boom"),
            "failed after 3 attempts: boom"
        );
    }
}
