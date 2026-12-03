//! `AutomationRuns` over `crate::automation_run`.

use std::collections::HashMap;
use std::sync::Arc;

use agentic_runtime::automation_run::AutomationRunError;
use agentic_runtime::automation_runs::{AutomationRunSnapshot, AutomationRunSummary};
use agentic_runtime::drivers::{AutomationRuns, InlineAutomation, StartAutomation};
use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

use super::PipelineDrivers;
use crate::automation_run;
use crate::platform::{PlatformContext, workspace_of};

#[async_trait]
impl AutomationRuns for PipelineDrivers {
    async fn start_as(&self, start: StartAutomation) -> Result<String, AutomationRunError> {
        let StartAutomation {
            request,
            scope,
            workspace_id,
            requester,
        } = start;
        automation_run::start_automation_run_as(self.db(), request, scope, workspace_id, requester)
            .await
    }

    fn spawn_drive(
        &self,
        run_id: String,
        platform: Arc<dyn PlatformContext>,
        cancel_rx: tokio::sync::watch::Receiver<bool>,
    ) {
        automation_run::spawn_automation_run_drive(
            self.deps.db.clone(),
            self.deps.runtime.clone(),
            run_id,
            platform,
            cancel_rx,
            self.deps.router.clone(),
        );
    }

    async fn snapshot(&self, run_id: &str) -> Result<AutomationRunSnapshot, AutomationRunError> {
        automation_run::get_automation_snapshot(self.db(), run_id).await
    }

    async fn list(
        &self,
        workspace_id: Uuid,
        workflow_ref: &str,
        limit: u64,
    ) -> Result<Vec<AutomationRunSummary>, AutomationRunError> {
        automation_run::list_automation_runs(self.db(), workspace_id, workflow_ref, limit).await
    }

    async fn run_inline(
        &self,
        inline: InlineAutomation,
    ) -> Result<HashMap<String, Value>, AutomationRunError> {
        let InlineAutomation {
            platform,
            automation,
            variables,
            render_context,
        } = inline;
        let automation: agentic_automation::AutomationConfig =
            serde_json::from_value(automation)
                .map_err(|e| AutomationRunError::Inline(format!("automation config: {e}")))?;
        let workspace = workspace_of(&platform);
        automation_run::run_inline_automation_with_render_context(
            workspace.as_ref(),
            automation,
            variables,
            render_context,
            None,
        )
        .await
    }
}

/// The decision commit's ports over the runtime's adapters (domain AC1d):
/// the run record and the decision task's queue row, both written on the
/// commit's own transaction.
pub(crate) static DECISION_PORTS: std::sync::LazyLock<
    agentic_automation::extension::DecisionPorts,
> = std::sync::LazyLock::new(|| agentic_automation::extension::DecisionPorts {
    ledger: Arc::new(agentic_runtime::run_ledger::DurableRunLedger),
    store: Arc::new(agentic_runtime::orchestrator::task_queue::DurableTaskQueue),
});
