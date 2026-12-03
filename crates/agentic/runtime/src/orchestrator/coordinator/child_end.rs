//! A delegated child's end: the run record's half and the queue's half on
//! one transaction, the crash-consistent child → parent handoff.
//!
//! These were `crud::complete_child_{done,failed}_txn`, written against the
//! durable adapters; the coordinator now makes the same two calls, in the same
//! order, through its ports (domain AC1e-0b), so atomicity and lock order are
//! unchanged.

use agentic_core::run_ledger::LedgerChildEnd;
use agentic_core::task_queue::{ChildOutcome, OutcomeStatus};
use sea_orm::{DatabaseConnection, DbErr, TransactionTrait};

use super::run_record::{CoordinatorPorts, ledger_store_err, queue_store_err};

/// Which child ended, for whom, and how.
pub(super) struct ChildEnd<'a> {
    pub(super) run_id: &'a str,
    pub(super) task_id: &'a str,
    pub(super) parent_id: &'a str,
}

/// Mark the child `done` with `answer` and record its outcome for the parent.
pub(super) async fn child_done(
    ports: &CoordinatorPorts,
    db: &DatabaseConnection,
    child: ChildEnd<'_>,
    answer: &str,
) -> Result<(), DbErr> {
    let txn = db.begin().await?;
    let end = LedgerChildEnd {
        run_id: child.run_id,
        task_status: "done",
        answer: Some(answer),
        error_message: None,
    };
    ports
        .ledger_tx
        .complete_child(&txn, end)
        .await
        .map_err(ledger_store_err)?;
    let outcome = ChildOutcome {
        child_task_id: child.task_id,
        parent_task_id: child.parent_id,
        status: OutcomeStatus::Done,
        answer: Some(answer),
    };
    ports
        .store_tx
        .record_outcome(&txn, outcome)
        .await
        .map_err(queue_store_err)?;
    txn.commit().await
}

/// Mark the child `status` (failed, cancelled, timed out) with
/// `error_message` and record its outcome for the parent.
pub(super) async fn child_failed(
    ports: &CoordinatorPorts,
    db: &DatabaseConnection,
    child: ChildEnd<'_>,
    status: &str,
    error_message: &str,
) -> Result<(), DbErr> {
    let outcome_status = OutcomeStatus::parse(status)
        .ok_or_else(|| DbErr::Custom(format!("unknown child outcome status {status:?}")))?;
    let txn = db.begin().await?;
    let end = LedgerChildEnd {
        run_id: child.run_id,
        task_status: status,
        answer: None,
        error_message: Some(error_message),
    };
    ports
        .ledger_tx
        .complete_child(&txn, end)
        .await
        .map_err(ledger_store_err)?;
    let outcome = ChildOutcome {
        child_task_id: child.task_id,
        parent_task_id: child.parent_id,
        status: outcome_status,
        answer: Some(error_message),
    };
    ports
        .store_tx
        .record_outcome(&txn, outcome)
        .await
        .map_err(queue_store_err)?;
    txn.commit().await
}
