//! Task outcome persistence for the crash-consistent child → parent handoff.
//!
//! A child's end writes its run row and this outcome on one transaction. The
//! coordinator makes those two writes itself, through `RunLedgerTx` and
//! `TaskStore` (`coordinator/child_end.rs`); the old two-table helpers are
//! test-only now and live in the test groups (domain AC1e-0c).

use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveValue::*, ColumnTrait, DbErr, EntityTrait, QueryFilter};

use super::now;
use crate::orchestrator::entity::task_outcome;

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
