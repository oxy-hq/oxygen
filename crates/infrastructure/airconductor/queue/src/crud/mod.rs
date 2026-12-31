//! Orchestrator-side CRUD: the durable task queue, per-child outcomes,
//! and startup recovery enumeration.
//!
//! Outcomes/recovery touch the `agentic_runs` row (lifecycle-owned)
//! transactionally with the orchestrator's tables; they pull `now()`
//! and `transition_run` from `lifecycle::crud` rather than duplicating
//! them.

pub mod adopt;
pub mod availability;
pub mod dead_letter;
pub mod enqueue;
pub mod groups;
pub mod history;
pub mod lanes;
pub mod outcomes;
pub mod pauses;
pub mod queue;
pub mod reap;
pub mod recovery;
pub mod retention;
pub mod retry;
pub mod workers;

pub use adopt::adopt_queued_task;
pub use dead_letter::{
    DeadLetterPorts, DeadLetterRun, deferral_dead_letter_message, fail_dead_lettered_run,
    reaper_dead_letter_message,
};
pub use enqueue::{
    DEDUPE_KEY_INDEX, KeyHeld, KeyedEnqueue, enqueue_task_once, is_dedupe_key_conflict,
    key_held_against,
};
pub use history::{TRANSITION_PURGE_BATCH, TRANSITION_RETENTION, purge_old_transitions};
pub use outcomes::{get_outcomes_for_parent, insert_task_outcome};
pub use pauses::{
    APP_FUNCTION_SCHEDULE_SCOPE, APP_FUNCTION_SCOPE, APP_FUNCTIONS_PAUSED_SCOPE, APP_SCOPE,
    APP_SCOPES, ORG_FUNCTIONS_PAUSED_SCOPE, cancel_held_runs, count_active_pauses,
    pause_matches_run_sql, purge_expired_pauses, run_is_app_held_sql, run_is_paused_sql,
    staff_pause_sql,
};
pub use queue::{
    DeferOutcome, HeartbeatOutcome, cancel_queued_task, cancel_queued_task_owned,
    cancel_queued_tasks_for_run, claim_task_under_root, complete_queue_task, defer_task,
    drain_claims_for_worker, enqueue_task, fail_orphaned_claim, fail_queue_task, get_queue_entry,
    heartbeat_queue_task, mark_released_roots_global, mark_task_global, release_claim,
    release_claims_for_worker, requeue_task, reset_task_to_queued, set_terminal_status_owned,
    update_queue_heartbeat,
};
pub use reap::{DeadTask, ReapOutcome, TASKS_DEAD_LETTERED, TASKS_REQUEUED, reap_stale_tasks};
pub use recovery::{
    LEASE_LIVENESS_SOURCE_TYPES, STRANDED_SOURCE_TYPES, find_pending_global_runs, find_stuck_runs,
};
pub use retention::{PurgeLimits, purge_completed_tasks_with_limits, purge_old_terminal_tasks};
pub use retry::{
    FailedAttempt, MAX_LAST_ERROR_CHARS, RetryState, cancel_waiting_retry, claimed_retry_state,
    fail_queue_task_recording, final_failure_message, jittered, requeue_failed_attempt,
    retry_state,
};
pub use workers::{
    WORKER_HEARTBEAT_SECS, WORKER_LIVE_SECS, WORKER_ROW_RETENTION_DAYS, WorkerRegistration,
    heartbeat_worker, host_of_worker_id, mark_worker_stopped, purge_old_workers,
};

/// The queue's clock for the timestamps it writes: the same wall clock the run
/// ledger uses, defined here so the queue names nothing of the ledger's crud.
pub fn now() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::Utc::now().fixed_offset()
}
