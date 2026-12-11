//! A delegated child's end on one transaction, as the tests write it.
//!
//! These were `crud::complete_child_{done,failed}_txn`. Production stopped
//! calling them when the coordinator began making the same two writes through
//! its ports (`coordinator/child_end.rs`, domain AC1e-0b), so they moved here
//! verbatim (domain AC1e-0c). The cases use them to stage a child's end.
//!
//! A copy of agentic-runtime's `tests/integration/child_end_txn.rs`, whose
//! `task_queue_port_test` still compares them with the direct writes; the
//! coordinator cases that stage a child's end with them moved here with the
//! worker (AC1 PR 2).

use agentic_core::run_ledger::{LedgerChildEnd, LedgerError, RunLedgerTx};
use agentic_core::task_queue::{ChildOutcome, OutcomeStatus, QueueError, TaskStore};
use agentic_runtime::run_ledger::DurableRunLedger;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{DatabaseConnection, DbErr, TransactionTrait};

fn ledger_db_err(e: LedgerError) -> DbErr {
    match e.source.downcast::<DbErr>() {
        Ok(db_err) => *db_err,
        Err(other) => DbErr::Custom(format!("run ledger, run {}: {other}", e.run_id)),
    }
}

fn queue_db_err(e: QueueError) -> DbErr {
    match e.source.downcast::<DbErr>() {
        Ok(db_err) => *db_err,
        Err(other) => DbErr::Custom(format!("task queue, task {}: {other}", e.task_id)),
    }
}

/// Atomically mark a child run as done AND record its outcome in a single
/// transaction. Combines `transition_run(done)` + `insert_task_outcome(done)`.
pub(crate) async fn complete_child_done_txn(
    db: &DatabaseConnection,
    child_run_id: &str,
    child_task_id: &str,
    parent_id: &str,
    answer: &str,
) -> Result<(), DbErr> {
    let txn = db.begin().await?;

    // 1. Update child run to done: the run record's write, through its
    // ledger on this transaction (domain AC1b).
    let end = LedgerChildEnd {
        run_id: child_run_id,
        task_status: "done",
        answer: Some(answer),
        error_message: None,
    };
    DurableRunLedger
        .complete_child(&txn, end)
        .await
        .map_err(ledger_db_err)?;

    // 2. Record the child's outcome (crash-consistent handoff): the queue's
    // write, through its port on the same transaction (domain AC1b).
    let outcome = ChildOutcome {
        child_task_id,
        parent_task_id: parent_id,
        status: OutcomeStatus::Done,
        answer: Some(answer),
    };
    DurableTaskQueue
        .record_outcome(&txn, outcome)
        .await
        .map_err(queue_db_err)?;

    txn.commit().await
}

/// How a child that did not finish ended: its status and its error. Grouped
/// so [`complete_child_failed_txn`] stays within five arguments.
pub(crate) struct ChildFailure<'a> {
    pub(crate) status: &'a str,
    pub(crate) error_message: &'a str,
}

/// Atomically mark a child run as failed/cancelled AND record its outcome in a
/// single transaction. Combines `transition_run(status)` + `insert_task_outcome`.
pub(crate) async fn complete_child_failed_txn(
    db: &DatabaseConnection,
    child_run_id: &str,
    child_task_id: &str,
    parent_id: &str,
    failure: ChildFailure<'_>,
) -> Result<(), DbErr> {
    let ChildFailure {
        status,
        error_message,
    } = failure;
    let outcome_status = OutcomeStatus::parse(status)
        .ok_or_else(|| DbErr::Custom(format!("unknown child outcome status {status:?}")))?;
    let txn = db.begin().await?;

    // 1. Update child run to failed/cancelled: the run record's write,
    // through its ledger on this transaction (domain AC1b).
    let end = LedgerChildEnd {
        run_id: child_run_id,
        task_status: status,
        answer: None,
        error_message: Some(error_message),
    };
    DurableRunLedger
        .complete_child(&txn, end)
        .await
        .map_err(ledger_db_err)?;

    // 2. Record the child's outcome (crash-consistent handoff): the queue's
    // write, through its port on the same transaction (domain AC1b).
    let outcome = ChildOutcome {
        child_task_id,
        parent_task_id: parent_id,
        status: outcome_status,
        answer: Some(error_message),
    };
    DurableTaskQueue
        .record_outcome(&txn, outcome)
        .await
        .map_err(queue_db_err)?;

    txn.commit().await
}
