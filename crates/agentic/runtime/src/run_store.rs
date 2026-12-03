//! [`DurableRunStore`]: the runtime's implementation of the kernel
//! [`RunStore`] port (domain R7), over `agentic_runs` and
//! `agentic_task_queue` and `agentic_run_events`.
//!
//! The connection comes with each call; the queue entry is read through the
//! kernel `TaskQueue` port the composition hands in (domain AC1e-0c-2), so
//! this names none of the queue's code. The pipeline builds it into
//! [`crate::agentic_state::AgenticState`], where a surface hands it to a
//! domain as a required value.

use std::sync::Arc;

use agentic_core::run_store::{QueueState, RunEvent, RunState, RunStore, RunStoreError};
use agentic_core::task_queue::TaskQueue;
use sea_orm::{DatabaseConnection, DbErr};

use crate::lifecycle::crud::{get_all_events, get_run};

/// Reads a run's row, its root task's queue entry and its events.
#[derive(Clone)]
pub struct DurableRunStore {
    queue: Arc<dyn TaskQueue<DatabaseConnection>>,
}

impl DurableRunStore {
    /// `queue` reads the run's root task entry.
    pub fn new(queue: Arc<dyn TaskQueue<DatabaseConnection>>) -> Self {
        Self { queue }
    }
}

impl std::fmt::Debug for DurableRunStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DurableRunStore").finish_non_exhaustive()
    }
}

fn fail(run_id: &str) -> impl FnOnce(DbErr) -> RunStoreError + '_ {
    move |e| RunStoreError {
        run_id: run_id.to_string(),
        source: Box::new(e),
    }
}

#[async_trait::async_trait]
impl RunStore<DatabaseConnection> for DurableRunStore {
    async fn run_state(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
    ) -> Result<Option<RunState>, RunStoreError> {
        let run = get_run(db, run_id).await.map_err(fail(run_id))?;
        Ok(run.map(|r| RunState {
            task_status: r.task_status,
            error_message: r.error_message,
            answer: r.answer,
        }))
    }

    async fn queue_state(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
    ) -> Result<Option<QueueState>, RunStoreError> {
        // A stored status no `QueueStatus` names is an error here, where the
        // raw row used to pass it through; only a writer outside the queue's
        // code could store one (domain AC1e-0c-2).
        let entry = self
            .queue
            .entry(db, run_id)
            .await
            .map_err(|e| RunStoreError {
                run_id: run_id.to_string(),
                source: Box::new(e),
            })?;
        Ok(entry.map(|q| QueueState {
            queue_status: q.status.as_str().to_string(),
        }))
    }

    async fn events(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
    ) -> Result<Vec<RunEvent>, RunStoreError> {
        let rows = get_all_events(db, run_id).await.map_err(fail(run_id))?;
        Ok(rows
            .into_iter()
            .map(|e| RunEvent {
                event_type: e.event_type,
                payload: e.payload,
            })
            .collect())
    }
}
