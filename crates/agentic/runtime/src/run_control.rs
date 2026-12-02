//! [`DurableRunControl`]: the runtime's implementation of the kernel
//! [`RunControl`] port (domain R7), over `agentic_runs` and
//! `agentic_task_queue`.
//!
//! The connection comes with each call, so the composition root builds it
//! with no database handle, only the [`RunObservers`] a retire tells, and
//! hands it to a domain as a required value.

use agentic_core::run_control::{RunControl, RunControlError};
use sea_orm::{DatabaseConnection, DbErr};

use crate::lifecycle::crud::request_cancel;
use crate::lifecycle::run_observers::RunObservers;
use crate::orchestrator::crud::recovery::retire_run;

/// Stops a run: the cross-process cancel request, and the retire.
#[derive(Debug, Clone)]
pub struct DurableRunControl {
    observers: RunObservers,
}

impl DurableRunControl {
    /// `observers` is told of each run this control retires.
    pub fn new(observers: RunObservers) -> Self {
        Self { observers }
    }
}

fn fail(run_id: &str) -> impl FnOnce(DbErr) -> RunControlError + '_ {
    move |e| RunControlError {
        run_id: run_id.to_string(),
        source: Box::new(e),
    }
}

#[async_trait::async_trait]
impl RunControl<DatabaseConnection> for DurableRunControl {
    async fn request_cancel(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
    ) -> Result<(), RunControlError> {
        request_cancel(db, run_id).await.map_err(fail(run_id))
    }

    async fn retire(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
        reason: &str,
    ) -> Result<(), RunControlError> {
        retire_run(db, run_id, reason, &self.observers)
            .await
            .map_err(fail(run_id))
    }
}
