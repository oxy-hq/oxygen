//! The worker side of [`super::task`]: resolve the app's workspace model, run
//! the task, report the outcome.
//!
//! **Which model.** The default model of the app's own workspace, through
//! `agentic-llm`'s prepared one-shot: its provider, its key. With none
//! resolvable the task stores a `skipped` note saying so.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome};
use agentic_core::task_executor::{TaskExecutor, until_cancelled};
use agentic_llm::ImageRequest;
use agentic_llm::one_shot::{OneShotCompleter, OneShotImageError};
use async_trait::async_trait;
use futures::FutureExt;
use sea_orm::DatabaseConnection;
use sentry::SentryFutureExt;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::ports::InsightsWorkspaces;
use super::run::{self, InsightModel};
use super::task::{INSIGHTS_AI_KIND, InsightsAiTask};

const AGENT_NAME: &str = "custom-app-session-insights";
const MAX_ANSWER_TOKENS: u32 = 1_500;

pub struct InsightsAiExecutor {
    pub db: DatabaseConnection,
    /// Opens the app's workspace for its model (`oxy-server`'s adapter).
    pub workspaces: Arc<dyn InsightsWorkspaces>,
}

/// The workspace's model, called privately: the request carries recorded
/// usage, so no inference span may hold its content.
pub struct WorkspaceModel(OneShotCompleter);

#[async_trait]
impl InsightModel for WorkspaceModel {
    fn name(&self) -> &str {
        self.0.model()
    }

    async fn ask(&self, system: &str, text: &str) -> Result<String, &'static str> {
        let request = ImageRequest {
            system,
            text,
            images: &[],
            max_tokens: Some(MAX_ANSWER_TOKENS),
            private: true,
        };
        self.0
            .complete_with_images(&request)
            .await
            .map_err(|e| match e {
                OneShotImageError::Failed { class, .. } => class,
                _ => "unsupported",
            })
    }
}

async fn workspace_model(
    db: &DatabaseConnection,
    task: &InsightsAiTask,
    workspaces: &dyn InsightsWorkspaces,
) -> Result<WorkspaceModel, String> {
    let opened = workspaces
        .open(db, task.workspace_id)
        .await
        .ok_or_else(|| "the app's workspace could not be loaded to read its model".to_string())?;
    let (models, workspace_id) = (opened.models, opened.workspace_id);
    agentic_llm::one_shot::prepare_one_shot(&*models, workspace_id, None, AGENT_NAME)
        .await
        .map(WorkspaceModel)
        .map_err(|_| "the app's workspace has no default model configured".to_string())
}

#[async_trait]
impl TaskExecutor for InsightsAiExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let task = InsightsAiTask::from_spec(&assignment.spec)?;
        let (event_tx, event_rx) = mpsc::channel(1);
        let (outcome_tx, outcome_rx) = mpsc::channel(1);
        let db = self.db.clone();
        let workspaces = self.workspaces.clone();
        let hub = oxy_telemetry::sentry_filter::custom_app_hub();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        tokio::spawn(
            async move {
                // A task dropped at a stop has written no note, as when the
                // note cannot be stored: the note is its one write, made
                // after the model answered.
                let writing = run_task(&db, &task, &*workspaces);
                let _ = outcome_tx.send(until_cancelled(&stop, writing).await).await;
                drop(event_tx);
            }
            .bind_hub(hub),
        );
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

async fn run_task(
    db: &DatabaseConnection,
    task: &InsightsAiTask,
    workspaces: &dyn InsightsWorkspaces,
) -> TaskOutcome {
    let Some(store) = oxy_observability::global::get_global() else {
        return TaskOutcome::Failed("observability capture is not configured".to_string());
    };
    let model = workspace_model(db, task, workspaces).await;
    let model_ref: Result<&dyn InsightModel, String> = match &model {
        Ok(m) => Ok(m),
        Err(why) => Err(why.clone()),
    };
    let ran = std::panic::AssertUnwindSafe(run::run(store, task, model_ref))
        .catch_unwind()
        .await;
    let metadata = json!({ "app_id": task.app_id, "kind": task.subject.kind() });
    let why = match ran {
        Ok(Ok(answer)) => {
            return TaskOutcome::Done {
                answer,
                metadata: Some(metadata),
            };
        }
        Ok(Err(why)) => why,
        Err(_) => "the task panicked".to_string(),
    };
    tracing::error!(app_id = %task.app_id, "{INSIGHTS_AI_KIND}: {why}");
    TaskOutcome::Failed(why)
}
