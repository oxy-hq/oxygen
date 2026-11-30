//! The schedule rows' CRUD, the HTTP layer's: list, get, update and delete,
//! scoped by `workspace_id`, plus the workspace-removal cleanup and the two
//! best-effort writes a fire records (its run, its last error).
//!
//! All operations are scoped by `workspace_id` (§12 FU4b): list filters,
//! get/update/delete return `NotFound` on cross-workspace access, create
//! stamps the row. The handler supplies `workspace_id` from the
//! `/{workspace_id}/...` path; clients never set it via the body.
//!
//! Out of `agentic_pipeline::scheduler` (depth agentic-4, A2), which
//! re-exports every item here at its old path. Everything here needs only this
//! crate's schedule entity and cron engine, beside [`super::create_schedule`].

use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, QueryFilter,
    Statement,
};

use super::{ScheduleError, ScheduleInput, next_after, validate_input};
use crate::lifecycle::entity::schedule;

/// Compute the next fire time for a schedule row. Convenience wrapper over
/// [`next_after`] for the tick, which already holds the row.
pub fn next_run_for(
    s: &schedule::Model,
    after: chrono::DateTime<chrono::Utc>,
) -> Result<chrono::DateTime<chrono::FixedOffset>, String> {
    next_after(&s.cron_expr, &s.timezone, after)
}

pub async fn list_schedules(
    db: &DatabaseConnection,
    workspace_id: uuid::Uuid,
) -> Result<Vec<schedule::Model>, ScheduleError> {
    Ok(schedule::Entity::find()
        .filter(schedule::Column::WorkspaceId.eq(workspace_id))
        .all(db)
        .await?)
}

pub async fn get_schedule(
    db: &DatabaseConnection,
    workspace_id: uuid::Uuid,
    id: &str,
) -> Result<schedule::Model, ScheduleError> {
    schedule::Entity::find_by_id(id.to_string())
        .filter(schedule::Column::WorkspaceId.eq(workspace_id))
        .one(db)
        .await?
        .ok_or(ScheduleError::NotFound)
}

pub async fn update_schedule(
    db: &DatabaseConnection,
    workspace_id: uuid::Uuid,
    id: &str,
    input: ScheduleInput,
) -> Result<schedule::Model, ScheduleError> {
    validate_input(&input)?;
    // Cross-workspace updates surface as NotFound (not Forbidden), so the
    // existence of a schedule in another workspace is not probeable.
    let existing = get_schedule(db, workspace_id, id).await?;
    let cadence_changed =
        existing.cron_expr != input.cron_expr || existing.timezone != input.timezone;
    let next = if cadence_changed {
        next_after(&input.cron_expr, &input.timezone, chrono::Utc::now())
            .map_err(ScheduleError::Invalid)?
    } else {
        existing.next_run_at
    };
    let question = if input.target_kind == "agent" {
        input.question.as_deref().map(|q| q.trim().to_string())
    } else {
        None
    };
    let model = schedule::ActiveModel {
        id: Set(existing.id),
        workspace_id: Set(existing.workspace_id),
        project_id: Set(existing.project_id),
        branch_id: Set(existing.branch_id),
        name: Set(input.name),
        target_kind: Set(input.target_kind),
        target_ref: Set(input.target_ref),
        question: Set(question),
        variables: Set(input.variables),
        cron_expr: Set(input.cron_expr),
        timezone: Set(input.timezone),
        enabled: Set(input.enabled),
        next_run_at: Set(next),
        last_fired_at: Set(existing.last_fired_at),
        last_run_id: Set(existing.last_run_id),
        last_error: Set(existing.last_error),
        // Carry the audit fields across — an edit isn't a reset, and
        // dropping them would erase visible "you missed N runs" state.
        missed_runs: Set(existing.missed_runs),
        last_missed_at: Set(existing.last_missed_at),
        created_at: Set(existing.created_at),
        updated_at: Set(crate::lifecycle::crud::now()),
    };
    Ok(schedule::Entity::update(model).exec(db).await?)
}

pub async fn delete_schedule(
    db: &DatabaseConnection,
    workspace_id: uuid::Uuid,
    id: &str,
) -> Result<(), ScheduleError> {
    let res = schedule::Entity::delete_many()
        .filter(schedule::Column::Id.eq(id.to_string()))
        .filter(schedule::Column::WorkspaceId.eq(workspace_id))
        .exec(db)
        .await?;
    if res.rows_affected == 0 {
        return Err(ScheduleError::NotFound);
    }
    Ok(())
}

/// Delete every schedule row belonging to a workspace. Called when a workspace
/// is deleted: schedules carry a plain `workspace_id` column with no FK, so the
/// database will not clean them up. An orphaned `health_eval` row in particular
/// keeps being selected by `agentic_pipeline::scheduler::tick_health_schedules` and enqueues health-eval
/// tasks for a workspace that no longer exists, piling up in the dead-letter
/// queue. Returns the number of rows removed.
pub async fn delete_workspace_schedules(
    db: &DatabaseConnection,
    workspace_id: uuid::Uuid,
) -> Result<u64, ScheduleError> {
    let res = schedule::Entity::delete_many()
        .filter(schedule::Column::WorkspaceId.eq(workspace_id))
        .exec(db)
        .await?;
    Ok(res.rows_affected)
}

/// Best-effort removal of a workspace's schedule rows, to be called *after* the
/// workspace has been deleted. Schedules carry a plain `workspace_id` with no FK,
/// so nothing cascades — an orphaned `health_eval` row keeps firing health-eval
/// tasks for the deleted workspace and piles them up in the dead-letter queue
/// (`monitor_scan` rows do the same). Shared by every workspace-removal path
/// (the workspace delete, the admin delete, and org deletion) so they stay in
/// sync. Logged, never fatal.
///
/// Lowered here from `oxy-app`'s `api::workspaces` (2026-11-16): two surfaces
/// that may not import each other (`oxy-api-workspaces`, `oxy-api-tenancy`)
/// both delete workspaces, and the scheduler owns the rows.
pub async fn cleanup_workspace_schedules(db: &DatabaseConnection, workspace_id: uuid::Uuid) {
    match delete_workspace_schedules(db, workspace_id).await {
        Ok(n) if n > 0 => {
            tracing::info!("Removed {} schedule(s) for workspace {}", n, workspace_id)
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(
            "Failed to delete schedules for workspace {}: {}",
            workspace_id,
            e
        ),
    }
}

/// Record a successful fire: link the run and clear any prior error, in
/// one UPDATE. Best-effort — the run is already seeded, so a failure here
/// doesn't lose work.
pub async fn record_fire_success(db: &DatabaseConnection, schedule_id: &str, run_id: &str) {
    if let Err(e) = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_schedules SET last_run_id = $1, last_error = NULL WHERE id = $2",
            [run_id.into(), schedule_id.into()],
        ))
        .await
    {
        tracing::warn!(target: "scheduler", %schedule_id, error = %e, "record fire success failed");
    }
}

/// Record the most recent fire/seed/cron failure for UI surfacing.
/// Best-effort observability — never blocks the loop.
pub async fn set_schedule_last_error(
    db: &DatabaseConnection,
    schedule_id: &str,
    msg: Option<&str>,
) {
    let msg: Option<String> = msg.map(str::to_string);
    if let Err(e) = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_schedules SET last_error = $1 WHERE id = $2",
            [msg.into(), schedule_id.into()],
        ))
        .await
    {
        tracing::warn!(target: "scheduler", %schedule_id, error = %e, "set last_error failed");
    }
}
