//! `oxy-api-custom-apps-agent`'s port
//! [`EnvironmentPreviewRuns`](oxy_api_custom_apps_agent::ports::EnvironmentPreviewRuns)
//! over the previews domain's run queue (`oxy_previews::queue::run`): the
//! `OXY_PREVIEW_RUNS` flag, registering a preview-mode automation run in the
//! caller's transaction, the queue step that starts it on the run queue this
//! adapter holds, a run's branch for a cancel, and ending the queued runs of
//! closed poll rows.

use std::sync::Arc;

use agentic_core::run_queue::RunQueue;
use oxy_api_custom_apps_agent::ports::{EnvironmentPreviewRuns, EnvironmentRun};
use oxy_previews::queue::run::{self as preview_runs, NewEnvironmentRun};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};
use uuid::Uuid;

/// [`EnvironmentPreviewRuns`] over `oxy_previews::queue::run`.
pub struct EnvironmentPreviewRunsAdapter {
    run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
}

impl EnvironmentPreviewRunsAdapter {
    /// The port, starting runs on `run_queue`.
    pub fn port(
        run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
    ) -> Arc<dyn EnvironmentPreviewRuns> {
        Arc::new(Self { run_queue })
    }
}

#[async_trait::async_trait]
impl EnvironmentPreviewRuns for EnvironmentPreviewRunsAdapter {
    fn enabled(&self) -> bool {
        preview_runs::runs_enabled()
    }

    async fn register(
        &self,
        txn: &DatabaseTransaction,
        run: EnvironmentRun<'_>,
    ) -> Result<(), DbErr> {
        preview_runs::register_environment_run(
            txn,
            NewEnvironmentRun {
                run_id: run.run_id,
                workspace_id: run.workspace_id,
                branch: run.branch,
                revision_id: run.revision_id,
                target_ref: run.automation_path,
                options: run.options,
                requested_by: run.requested_by,
            },
        )
        .await
    }

    async fn advance(&self, db: &DatabaseConnection, workspace_id: Uuid) -> Result<(), DbErr> {
        preview_runs::advance(db, self.run_queue.as_ref(), workspace_id)
            .await
            .map(|_| ())
    }

    async fn procedure_run_branch(
        &self,
        db: &DatabaseConnection,
        run_id: Uuid,
    ) -> Result<Option<String>, DbErr> {
        preview_runs::procedure_run_branch(db, run_id).await
    }

    async fn end_queued_of_closed_polls(
        &self,
        db: &DatabaseConnection,
        only: Option<Uuid>,
    ) -> Result<(), DbErr> {
        preview_runs::end_queued_of_closed_polls(db, only).await
    }
}
