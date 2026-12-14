//! What an ask queues. The run id names the subject ([`InsightsAiTask::run_id`]),
//! so the first ask queues its run and a repeat finds it there. A subject whose
//! run ended without a `done` note (the model call failed, the workspace had no
//! model, or the run died) is asked again by putting that same run back on the
//! queue, and only from a terminal queue state: an ask while the run is queued
//! or running queues nothing, so two people retrying at once pay for one call.
//!
//! The reset-in-place retry the pipeline's run retry uses
//! (`agentic_pipeline::retry`): the queue row's guarded reset is the lock.

use std::future::Future;

use agentic_core::airconductor::TaskScope;
use sea_orm::{DatabaseConnection, DbErr, SqlErr};

use super::task::{InsightsAiTask, enqueue};

#[derive(Debug, thiserror::Error)]
pub enum AskError {
    #[error("{0}")]
    Queue(#[from] DbErr),
    #[error("the subject's notes could not be read: {0}")]
    Notes(String),
}

/// Queue what this ask needs. `Ok(false)` when nothing new was queued: the
/// subject's run is still queued or running, or a `done` note answers it.
/// `latest_status` reads the status of the subject's newest note; it is only
/// read when the run exists already.
pub async fn queue_ask<F, Fut>(
    db: &DatabaseConnection,
    task: &InsightsAiTask,
    latest_status: F,
) -> Result<bool, AskError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Option<String>, String>>,
{
    if enqueue(db, task).await? {
        return Ok(true);
    }
    let latest = latest_status().await.map_err(AskError::Notes)?;
    if latest.as_deref() == Some("done") {
        return Ok(false);
    }
    Ok(revive(db, task).await?)
}

/// Put the subject's ended run back on the queue. `false` when its task is
/// still queued or claimed: that run's note is on the way.
async fn revive(db: &DatabaseConnection, task: &InsightsAiTask) -> Result<bool, DbErr> {
    let run_id = task.run_id();
    if oxy_airconductor::crud::reset_task_to_queued(db, &run_id).await? == 0 {
        // Zero rows is two states: the task is live, or its ended row was
        // purged (`purge_old_terminal_tasks`) and only the run is left.
        if oxy_airconductor::crud::get_queue_entry(db, &run_id)
            .await?
            .is_some()
        {
            return Ok(false);
        }
        let spec = task.spec().map_err(|e| DbErr::Custom(e.to_string()))?;
        let queued = oxy_airconductor::crud::enqueue_task(
            db,
            &run_id,
            &run_id,
            None,
            &spec,
            None,
            TaskScope::Global,
        )
        .await;
        match queued {
            Ok(()) => {}
            Err(e) if matches!(e.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
                return Ok(false);
            }
            Err(e) => return Err(e),
        }
    }
    agentic_runtime::crud::reset_run_for_retry(db, &run_id).await?;
    tracing::info!(app_id = %task.app_id, %run_id, "session insights asked again");
    Ok(true)
}
