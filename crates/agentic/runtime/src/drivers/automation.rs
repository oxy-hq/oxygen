//! [`AutomationRuns`]: the automation driver port.

use std::collections::HashMap;
use std::sync::Arc;

use crate::automation_run::AutomationRunError;
use agentic_core::airconductor::TaskScope;
use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

use crate::automation_request::StartAutomationRequest;
use crate::automation_runs::{AutomationRunSnapshot, AutomationRunSummary};
use crate::platform::{PlatformContext, Requester};

/// `agentic_pipeline::automation_run::start_automation_run_as`'s arguments.
pub struct StartAutomation {
    pub request: StartAutomationRequest,
    /// Who drives the seeded run: `Scoped` when the caller spawns its drive
    /// right after ([`AutomationRuns::spawn_drive`]), `Global` for the queue.
    pub scope: TaskScope,
    pub workspace_id: Uuid,
    /// Recorded on the run, so a driver without this request rebuilds the
    /// requester's context.
    pub requester: Option<Requester>,
}

impl StartAutomation {
    /// A start whose scope follows who asked: a run started for a requester
    /// goes on the queue (`Global`), driven by whichever worker claims it as
    /// that requester; one with none is `Scoped`, for the caller to drive
    /// ([`AutomationRuns::spawn_drive`]). The transport builds its start here,
    /// so it names no queue vocabulary.
    pub fn new(
        request: StartAutomationRequest,
        workspace_id: Uuid,
        requester: Option<Requester>,
    ) -> Self {
        let scope = if requester.is_some() {
            TaskScope::Global
        } else {
            TaskScope::Scoped
        };
        Self {
            request,
            scope,
            workspace_id,
            requester,
        }
    }
}

/// An automation run inline, in the caller's task
/// (`run_inline_automation_with_render_context`).
pub struct InlineAutomation {
    pub platform: Arc<dyn PlatformContext>,
    /// The automation's config, serialized: `agentic_automation::AutomationConfig`
    /// as the caller stores it. A value that does not read back is
    /// [`AutomationRunError::Inline`].
    pub automation: Value,
    pub variables: Option<Value>,
    pub render_context: Option<Value>,
}

/// Seed, drive, read and inline automation runs.
#[async_trait]
pub trait AutomationRuns: Send + Sync {
    /// `start_automation_run_as`: the seeded run's id.
    async fn start_as(&self, start: StartAutomation) -> Result<String, AutomationRunError>;

    /// `spawn_automation_run_drive`: drive a `Scoped` run on this process, on
    /// the drivers' database, runtime state and router. Returns at once.
    fn spawn_drive(
        &self,
        run_id: String,
        platform: Arc<dyn PlatformContext>,
        cancel_rx: tokio::sync::watch::Receiver<bool>,
    );

    /// `get_automation_snapshot`.
    async fn snapshot(&self, run_id: &str) -> Result<AutomationRunSnapshot, AutomationRunError>;

    /// `list_automation_runs`.
    async fn list(
        &self,
        workspace_id: Uuid,
        workflow_ref: &str,
        limit: u64,
    ) -> Result<Vec<AutomationRunSummary>, AutomationRunError>;

    /// `run_inline_automation_with_render_context`, with no inline agent
    /// runner (its only caller passes none).
    async fn run_inline(
        &self,
        inline: InlineAutomation,
    ) -> Result<HashMap<String, Value>, AutomationRunError>;
}
