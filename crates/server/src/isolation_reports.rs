//! Where an isolated run's report goes when the run fails.
//!
//! A run that ends `Done` hands its report to the coordinator as the outcome's
//! metadata, which lands in `agentic_runs.task_metadata`. `TaskOutcome::Failed`
//! carries only a message, so a run that reached a sandbox and then failed
//! (a non-zero exit, a timeout, an environment error) records its report here
//! first, into the same column: the admin Sandboxes page reads the sandbox,
//! exit and acquire of a failed run where it reads a finished one's. The
//! failure that follows leaves `task_metadata` as it is.

use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use serde_json::Value;

#[async_trait]
pub trait RunReports: Send + Sync {
    /// Best effort: a report that cannot be written is logged, and the run
    /// still ends with its own outcome.
    async fn record_failed(&self, run_id: &str, report: Value);
}

/// The production [`RunReports`]: a merge into the run's `task_metadata`.
pub struct RunReportsInDb {
    pub db: DatabaseConnection,
}

#[async_trait]
impl RunReports for RunReportsInDb {
    async fn record_failed(&self, run_id: &str, report: Value) {
        if let Err(e) = agentic_runtime::crud::merge_task_metadata(&self.db, run_id, report).await {
            tracing::warn!(%run_id, error = %e, "isolated run: the failed run's report was not kept");
        }
    }
}

/// Keeps what was recorded, for the executors' tests.
#[cfg(test)]
#[derive(Default)]
pub struct RecordedReports(pub std::sync::Mutex<Vec<(String, Value)>>);

#[cfg(test)]
#[async_trait]
impl RunReports for RecordedReports {
    async fn record_failed(&self, run_id: &str, report: Value) {
        self.0
            .lock()
            .expect("not poisoned")
            .push((run_id.to_string(), report));
    }
}

#[cfg(test)]
impl RecordedReports {
    pub fn taken(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut *self.0.lock().expect("not poisoned"))
    }
}
