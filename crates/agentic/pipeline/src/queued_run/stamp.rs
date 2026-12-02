//! [`AnalyticsExecutionStamp`]: the analytics domain's execution stamp as the
//! `agentic_runtime::queued_run::ExecutionStamp` port.
//!
//! The statements and the table stay in `agentic_analytics::extension`; this
//! adapter only forwards to them and maps the domain's row into the port's
//! [`RunExecution`] (depth agentic-4, B0).

use agentic_runtime::queued_run::{ExecutionStamp, RunExecution};
use async_trait::async_trait;
use sea_orm::{DatabaseConnection, DbErr};

/// The one implementation of [`ExecutionStamp`]: the analytics functions of
/// the same names, unchanged.
pub struct AnalyticsExecutionStamp;

#[async_trait]
impl ExecutionStamp for AnalyticsExecutionStamp {
    async fn begin(&self, db: &DatabaseConnection, run_id: &str) -> Result<bool, DbErr> {
        crate::run_execution::begin_execution(db, run_id).await
    }

    async fn beat(&self, db: &DatabaseConnection, run_id: &str) -> Result<bool, DbErr> {
        crate::run_execution::beat_execution(db, run_id).await
    }

    async fn get(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
    ) -> Result<Option<RunExecution>, DbErr> {
        Ok(crate::run_execution::get_run_execution(db, run_id)
            .await?
            .map(|e| RunExecution {
                started_at: e.started_at,
                heartbeat_at: e.heartbeat_at,
            }))
    }
}
