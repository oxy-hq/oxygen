//! Brief agents: `instructions:` only, answered by one model call
//! ([`agentic_analytics::is_brief_agent`]).
//!
//! Checked before a runtime is picked, on every entry, so a brief agent never
//! reaches the react preflight, which would refuse it for having no database.

use std::sync::Arc;

use agentic_analytics::config::AgentConfig;
use agentic_analytics::{AnalyticsEvent, BriefParams};
use agentic_core::handle::{PipelineHandle, PipelineOutcome};
use sea_orm::DatabaseConnection;
use serde_json::Value;

use crate::PipelineError;
use crate::headless::HeadlessError;
use crate::platform::PlatformContext;
use crate::react_served::RUNTIME_KEY;

/// The `runtime` stamp of a brief run.
const BRIEF: &str = "brief";

/// Whose brief run this is, and what it answers.
pub(crate) struct BriefRun<'a> {
    pub agent_id: &'a str,
    pub workspace_id: uuid::Uuid,
    pub question: String,
}

/// The metadata patch that records a brief run.
pub(crate) fn stamp() -> Value {
    serde_json::json!({ RUNTIME_KEY: BRIEF })
}

/// [`stamp`] on a row someone else inserted (a queued chat, an automation
/// step). Nothing routes on it, so a failed write is only logged.
pub(crate) async fn stamp_existing(db: &DatabaseConnection, run_id: &str) {
    if let Err(e) = agentic_runtime::crud::merge_run_metadata(db, run_id, stamp()).await {
        tracing::warn!(run_id, error = %e, "brief: runtime stamp not written");
    }
}

/// Starts the one call.
pub(crate) async fn start(
    platform: &Arc<dyn PlatformContext>,
    config: AgentConfig,
    run: BriefRun<'_>,
) -> Result<PipelineHandle<AnalyticsEvent>, PipelineError> {
    let project_model = platform
        .resolve_model(config.llm.model_ref.as_deref(), config.llm.model.is_some())
        .await;
    let params = BriefParams {
        config,
        agent_id: run.agent_id.to_string(),
        workspace_id: run.workspace_id,
        question: run.question,
        project_model,
        llm: crate::run_llm::shared_factory(platform),
    };
    agentic_analytics::start_brief_pipeline(params)
        .await
        .map_err(|e| PipelineError::Build(e.to_string()))
}

/// The answer text, for a caller with no run row.
pub(crate) async fn run_headless(
    platform: &Arc<dyn PlatformContext>,
    config: AgentConfig,
    agent_id: &str,
    question: String,
) -> Result<String, HeadlessError> {
    let run = BriefRun {
        agent_id,
        workspace_id: platform.workspace_id(),
        question,
    };
    let started = start(platform, config, run).await;
    let mut handle = started.map_err(|e| HeadlessError::Run(e.to_string()))?;
    match handle.outcomes.recv().await {
        Some(PipelineOutcome::Done { answer, .. }) => Ok(answer),
        Some(PipelineOutcome::Failed(message)) => Err(HeadlessError::Run(message)),
        _ => Err(HeadlessError::Run("the brief run ended early".into())),
    }
}
