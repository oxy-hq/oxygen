//! Ending the run of a task the queue dead-lettered.
//!
//! A queue row reaches `dead` two ways: the reaper finds its claim abandoned
//! with `max_claims` spent ([`super::queue::reap_stale_tasks`]), or a deferral
//! waits past its domain's ceiling ([`super::queue::defer_task`]). Either way
//! nothing claims the row again, so unless something ends the run it reads
//! `running` for ever: `find_pending_global_runs` wants a `queued` row and no
//! alert keys on a run that looks in flight.
//!
//! Who ends it follows the liveness rule (`internal-docs/worker-fleet.md`,
//! "How a process decides a run is alive"). A run with a fresh driver lease,
//! or with another entry of its tree still `queued` / `claimed`, is held: its
//! driver hears the dead-letter as a `Failed` outcome (the deferral path
//! forwards one; a reaper dead-letter under a live driver reaches it as the
//! lost claim's outcome, rewritten by `DurableTransport`) and ends the run
//! through the coordinator, which applies the parent's retry policy. Only a
//! run nothing holds is failed here, in one statement that re-checks both
//! conditions and never rewrites a terminal status.

use std::sync::Arc;

use agentic_core::run_ledger::{LedgerError, RunLedger};
use agentic_core::run_observers::RunObservers;
use sea_orm::{DatabaseConnection, DbErr};

/// What a dead letter ends its run through (domain AC1e-0c): the run record's
/// port and the host's observers. The queue names no ledger adapter; the
/// composition hands one in, so this module can leave with the queue.
#[derive(Clone)]
pub struct DeadLetterPorts {
    ledger: Arc<dyn RunLedger<DatabaseConnection>>,
    observers: RunObservers,
}

impl DeadLetterPorts {
    /// `ledger` writes the run's end; `observers` is told the root failed,
    /// after the commit. Both required: the host's, or `RunObservers::none()`.
    pub fn new(ledger: Arc<dyn RunLedger<DatabaseConnection>>, observers: RunObservers) -> Self {
        Self { ledger, observers }
    }
}

impl std::fmt::Debug for DeadLetterPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeadLetterPorts")
            .field("observers", &self.observers)
            .finish_non_exhaustive()
    }
}

/// A ledger port's error as the `DbErr` it wraps when it wraps one, so a log
/// reads as it did before the write went through the port.
fn ledger_db_err(e: LedgerError) -> DbErr {
    match e.source.downcast::<DbErr>() {
        Ok(db_err) => *db_err,
        Err(other) => DbErr::Custom(format!("run ledger, run {}: {other}", e.run_id)),
    }
}

/// The run error for a task dead-lettered by a deferral ceiling.
pub fn deferral_dead_letter_message(reason: &str) -> String {
    format!("dead-lettered after waiting past its queue ceiling: {reason}")
}

/// The run error for a task the reaper dead-lettered: every claim's worker
/// stopped heartbeating before the task finished.
pub fn reaper_dead_letter_message(claims: i32) -> String {
    format!(
        "dead-lettered after {claims} claims: each worker stopped heartbeating before \
         the task finished"
    )
}

/// What [`fail_dead_lettered_run`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeadLetterRun {
    /// The root run (and its non-terminal descendants) is now `failed`.
    Failed { run_id: String },
    /// Left alone: already terminal, or held by a live driver or a live
    /// queue entry, whose driver ends it.
    Held { run_id: String },
    /// No run row owns the task.
    NoRun,
}

/// Fail the root run owning dead-lettered `task_id`, **unless something still
/// holds it**. See the module docs for the rule.
/// `ports.observers` is told the root failed, after the commit.
pub async fn fail_dead_lettered_run(
    db: &DatabaseConnection,
    task_id: &str,
    error: &str,
    ports: &DeadLetterPorts,
) -> Result<DeadLetterRun, DbErr> {
    // The run record's own writes, through its ledger (domain AC1b): the
    // guarded statement and the wake of the run's streams are the runtime's.
    let ledger = &ports.ledger;
    let Some(run_id) = ledger
        .owning_root(db, task_id)
        .await
        .map_err(ledger_db_err)?
    else {
        return Ok(DeadLetterRun::NoRun);
    };
    let root_failed = ledger
        .fail_unheld_tree(db, &run_id, error)
        .await
        .map_err(ledger_db_err)?;
    if !root_failed {
        return Ok(DeadLetterRun::Held { run_id });
    }
    ports.observers.root_run_failed(&run_id).await;
    Ok(DeadLetterRun::Failed { run_id })
}

/// End the run of a task the reaper just dead-lettered, unless something still
/// holds it (see the module docs). The reaper used to stop at the queue
/// row, leaving the run `running` with nothing that would ever select it.
///
/// Best-effort: the row is `dead` and counted already, so a failure is logged
/// and the run stays as it was.
pub(super) async fn end_reaped_run(
    db: &DatabaseConnection,
    task_id: &str,
    claims: i32,
    ports: &DeadLetterPorts,
) {
    let error = reaper_dead_letter_message(claims);
    match fail_dead_lettered_run(db, task_id, &error, ports).await {
        Ok(DeadLetterRun::Failed { run_id }) => tracing::warn!(
            target: "background", %task_id, %run_id,
            "run failed: the reaper dead-lettered its task and nothing is driving it"
        ),
        Ok(outcome) => tracing::debug!(
            target: "background", %task_id, ?outcome,
            "reaper dead-letter: run left to its driver"
        ),
        Err(e) => tracing::error!(
            target: "background", %task_id, error = %e,
            "reaper dead-letter: could not end its run"
        ),
    }
}
