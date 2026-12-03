//! Task outcome persistence and multi-table transactional helpers for the
//! crash-consistent child → parent handoff.

use agentic_core::run_ledger::{LedgerChildEnd, RunLedgerTx};
use agentic_core::task_queue::{ChildOutcome, OutcomeStatus, TaskStore};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::*, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter,
    TransactionTrait,
};

use crate::lifecycle::crud::now;
use crate::orchestrator::entity::task_outcome;
use crate::orchestrator::task_queue::{DurableTaskQueue, queue_db_err};
use crate::run_ledger::{DurableRunLedger, ledger_db_err};

/// Atomically record a child task's outcome. This is the **single source of
/// truth** for whether a child has completed and what it returned. Written
/// before the parent's `task_metadata` is updated, so crash recovery can
/// reconstruct fan-out state from this table alone.
///
/// Uses upsert so retries and recovery are idempotent.
pub async fn insert_task_outcome<C: sea_orm::ConnectionTrait>(
    db: &C,
    child_id: &str,
    parent_id: &str,
    status: &str,
    answer: Option<&str>,
) -> Result<(), DbErr> {
    let model = task_outcome::ActiveModel {
        child_id: Set(child_id.to_string()),
        parent_id: Set(parent_id.to_string()),
        status: Set(status.to_string()),
        answer: Set(answer.map(ToString::to_string)),
        created_at: Set(now()),
    };
    match task_outcome::Entity::insert(model)
        .on_conflict(
            OnConflict::column(task_outcome::Column::ChildId)
                .update_columns([task_outcome::Column::Status, task_outcome::Column::Answer])
                .to_owned(),
        )
        .exec(db)
        .await
    {
        Ok(_) | Err(DbErr::RecordNotInserted) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Atomically mark a child run as done AND record its outcome in a single
/// transaction. Combines `transition_run(done)` + `insert_task_outcome(done)`.
pub async fn complete_child_done_txn(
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

/// Atomically mark a child run as failed/cancelled AND record its outcome in a
/// single transaction. Combines `transition_run(status)` + `insert_task_outcome`.
pub async fn complete_child_failed_txn(
    db: &DatabaseConnection,
    child_run_id: &str,
    child_task_id: &str,
    parent_id: &str,
    status: &str,
    error_message: &str,
) -> Result<(), DbErr> {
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

/// Load all persisted child outcomes for a given parent task.
/// Used by `Coordinator::from_db` to reconstruct `WaitingOnChildren` state
/// without relying on `task_metadata` JSONB.
pub async fn get_outcomes_for_parent<C: sea_orm::ConnectionTrait>(
    db: &C,
    parent_id: &str,
) -> Result<Vec<task_outcome::Model>, DbErr> {
    task_outcome::Entity::find()
        .filter(task_outcome::Column::ParentId.eq(parent_id))
        .all(db)
        .await
}
