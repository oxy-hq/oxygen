//! Retiring a run: its live queue rows cancelled and its tree failed, in one
//! transaction, through the queue's and the run ledger's ports.
//!
//! Beside [`crate::run_control`], its one runtime caller, rather than in the
//! queue's crud (domain AC1e-0c-2): it names only ports, so it stays on the
//! run side when the queue lifts into its own crate.

use std::sync::Arc;

use agentic_core::run_ledger::{LedgerError, RunLedgerTx};
use agentic_core::run_observers::RunObservers;
use agentic_core::task_queue::{QueueError, TaskQueue};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};

/// Retire a run and its live queue rows **in one transaction**.
///
/// Both writes or neither. The order matters (queue rows first:
/// `claim_task_under_root` has no run-status predicate, so a terminal run
/// with `queued` rows stays claimable), but ordering alone is not enough — cancelling the queue rows
/// removes the run from `find_pending_global_runs`, whose selection requires a
/// `queued`, non-scope-owned row. So if the terminal write then failed, nothing
/// would ever select that run again and it would sit non-terminal forever.
/// Rolling both back leaves the run exactly as it was, and the next tick
/// genuinely retries the whole step.
///
/// `ports.observers` is told the root failed, after the commit.
pub async fn retire_run(
    db: &DatabaseConnection,
    run_id: &str,
    reason: &str,
    ports: &RetirePorts,
) -> Result<(), DbErr> {
    retire_run_with_message(db, run_id, &format!("recovery failed: {reason}"), ports).await
}

/// What [`retire_run`] writes through (domain AC1e-0c): the queue's half and
/// the run record's half, both on the transaction it opens, and the host's
/// observers. Ports, not adapters, so the retire names neither table's code;
/// the composition hands them in.
#[derive(Clone)]
pub struct RetirePorts {
    queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
    ledger: Arc<dyn RunLedgerTx<DatabaseTransaction>>,
    observers: RunObservers,
}

impl RetirePorts {
    /// `queue` cancels the run's live queue rows and `ledger` fails its tree,
    /// on one transaction; `observers` is told the root failed, after the
    /// commit. All required: the host's observers, or `RunObservers::none()`.
    pub fn new(
        queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
        ledger: Arc<dyn RunLedgerTx<DatabaseTransaction>>,
        observers: RunObservers,
    ) -> Self {
        Self {
            queue,
            ledger,
            observers,
        }
    }
}

impl std::fmt::Debug for RetirePorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetirePorts")
            .field("observers", &self.observers)
            .finish_non_exhaustive()
    }
}

/// A port's error as the `DbErr` it wraps when it wraps one, so a caller's log
/// reads as it did before the writes went through the ports. Also the run
/// side's mapping for its other queue-port callers (`function_schedule`).
pub(crate) fn queue_db_err(e: QueueError) -> DbErr {
    match e.source.downcast::<DbErr>() {
        Ok(db_err) => *db_err,
        Err(other) => DbErr::Custom(format!("task queue, task {}: {other}", e.task_id)),
    }
}

/// See [`queue_db_err`].
fn ledger_db_err(e: LedgerError) -> DbErr {
    match e.source.downcast::<DbErr>() {
        Ok(db_err) => *db_err,
        Err(other) => DbErr::Custom(format!("run ledger, run {}: {other}", e.run_id)),
    }
}

/// The body of [`retire_run`]: both writes in one transaction, with the
/// caller supplying the whole `error_message`.
async fn retire_run_with_message(
    db: &DatabaseConnection,
    run_id: &str,
    error_message: &str,
    ports: &RetirePorts,
) -> Result<(), DbErr> {
    use sea_orm::TransactionTrait;

    let txn = db.begin().await?;
    // The queue rows first, then the tree's run rows, on one transaction:
    // the queue's write and the run record's, each through its port (domain
    // AC1b). Why the order and the shared transaction matter: above.
    ports
        .queue
        .cancel_for_run(&txn, run_id)
        .await
        .map_err(queue_db_err)?;
    ports
        .ledger
        .fail_tree(&txn, run_id, error_message)
        .await
        .map_err(ledger_db_err)?;
    txn.commit().await?;
    // Retired or dead-lettered is terminal. The observer reads the row, so a
    // root that had already finished (and kept its own outcome) is told apart.
    ports.observers.root_run_failed(run_id).await;
    Ok(())
}
