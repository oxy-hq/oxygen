//! The worker registry: which processes drive queue work, by heartbeat.
//!
//! `agentic_task_queue.worker_id` says who holds a claim, so until this table
//! a worker existed, to an operator, only while it held one: an idle fleet
//! looked like no fleet, and a worker that died between tasks left no trace
//! at all. A process now writes its own row (`agentic_workers`, runtime
//! migration `AddQueueOperatorTables`) from the background loop it already
//! runs ([`crate::background`]) and stamps `stopped_at` on a clean exit.
//!
//! **The registry is a view, never a gate.** Nothing claims, reaps or routes
//! by it: liveness for those is the claim's own heartbeat and the run's driver
//! lease, which are fenced. A registry write that fails is logged and retried
//! on the next beat, and a missing row changes what the console shows, not
//! what the queue does.

use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, Statement};

/// How often a process refreshes its registry row.
pub const WORKER_HEARTBEAT_SECS: u64 = 15;

/// A worker whose row is older than this, and has no `stopped_at`, is shown
/// as lost: three missed beats.
pub const WORKER_LIVE_SECS: i64 = 45;

/// How long a stopped or lost worker's row is kept: long enough to answer
/// "what was running when this task failed" for a week of deploys.
pub const WORKER_ROW_RETENTION_DAYS: i64 = 7;

/// What a process says about itself. The id is the one its claims carry
/// (`transport::process_worker_id`), so the registry joins to the queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRegistration {
    pub worker_id: String,
    /// The fleet role (`worker`, `serve`, `ide`, `all`).
    pub role: String,
    pub host: String,
    pub version: String,
    pub commit_sha: Option<String>,
    /// The process's in-flight cap for queue-claimed work.
    pub max_inflight: i32,
}

/// The host segment of a process worker id (`{env}·{host}·{short}`), or the
/// whole id when it is not in that form (a legacy `worker-<uuid>`).
pub fn host_of_worker_id(worker_id: &str) -> &str {
    let mut parts = worker_id.split('·');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(_env), Some(host), Some(_short), None) if !host.is_empty() => host,
        _ => worker_id,
    }
}

/// Write this process's row: insert on the first beat, refresh after. A beat
/// also clears `stopped_at`, so a process whose stop was recorded early (two
/// loops share one id in `oxy serve`) reads as live again while it still beats.
pub async fn heartbeat_worker(
    db: &impl ConnectionTrait,
    worker: &WorkerRegistration,
) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO agentic_workers \
             (worker_id, role, host, version, commit_sha, max_inflight, started_at, last_seen_at) \
         VALUES ($1, $2, $3, $4, $5, $6, now(), now()) \
         ON CONFLICT (worker_id) DO UPDATE \
         SET last_seen_at = now(), stopped_at = NULL, role = EXCLUDED.role, \
             max_inflight = EXCLUDED.max_inflight",
        [
            worker.worker_id.as_str().into(),
            worker.role.as_str().into(),
            worker.host.as_str().into(),
            worker.version.as_str().into(),
            worker.commit_sha.clone().into(),
            worker.max_inflight.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// Record a clean exit. `false` when the process never registered.
pub async fn mark_worker_stopped(
    db: &impl ConnectionTrait,
    worker_id: &str,
) -> Result<bool, DbErr> {
    let res = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_workers SET stopped_at = now() \
             WHERE worker_id = $1 AND stopped_at IS NULL",
            [worker_id.into()],
        ))
        .await?;
    Ok(res.rows_affected() == 1)
}

/// Delete rows of workers gone for [`WORKER_ROW_RETENTION_DAYS`]: every deploy
/// mints a new id per pod, so without this the table grows for ever.
pub async fn purge_old_workers(db: &impl ConnectionTrait) -> Result<u64, DbErr> {
    let res = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "DELETE FROM agentic_workers \
             WHERE last_seen_at < now() - make_interval(days => $1)",
            [(WORKER_ROW_RETENTION_DAYS as i32).into()],
        ))
        .await?;
    Ok(res.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_is_the_middle_segment_of_a_process_worker_id() {
        assert_eq!(
            host_of_worker_id("prod·ip-10-2-3-4·5f3a9c1b"),
            "ip-10-2-3-4"
        );
    }

    #[test]
    fn an_id_in_another_form_is_its_own_host() {
        for id in ["worker-123", "a·b", "a·b·c·d", "a··c"] {
            assert_eq!(host_of_worker_id(id), id);
        }
    }

    /// Three beats: one late beat must not flip a healthy worker to lost.
    #[test]
    fn a_worker_is_lost_only_after_three_missed_beats() {
        assert_eq!(WORKER_LIVE_SECS, 3 * WORKER_HEARTBEAT_SECS as i64);
    }
}
