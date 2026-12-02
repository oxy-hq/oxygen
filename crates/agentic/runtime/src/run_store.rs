//! [`DurableRunStore`]: the runtime's implementation of the kernel
//! [`RunStore`] port (domain R7), over `agentic_runs` and
//! `agentic_task_queue` and `agentic_run_events`.
//!
//! Stateless: the connection comes with each call. The pipeline builds it into
//! [`crate::agentic_state::AgenticState`], where a surface hands it to a
//! domain as a required value.

use agentic_core::run_store::{QueueState, RunEvent, RunState, RunStore, RunStoreError};
use sea_orm::{DatabaseConnection, DbErr};

use crate::lifecycle::crud::{get_all_events, get_run};
use crate::orchestrator::crud::queue::get_queue_entry;

/// Reads a run's row, its root task's queue entry and its events.
#[derive(Debug, Clone, Copy, Default)]
pub struct DurableRunStore;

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
        let entry = get_queue_entry(db, run_id).await.map_err(fail(run_id))?;
        Ok(entry.map(|q| QueueState {
            queue_status: q.queue_status,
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
