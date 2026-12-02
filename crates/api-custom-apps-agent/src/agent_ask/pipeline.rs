//! The pipeline a custom-app ask is driven with.
//!
//! One definition for the two places that build it: the start handler, which
//! drives the ask in the request's process today, and
//! [`super::executor::AgentAskExecutor`], which drives one a driver claimed
//! from the queue. Sharing it is what makes "a queued ask is driven the way
//! the handler drives it" a fact about the code rather than a claim about two
//! copies: the thread travels (a follow-up sees its earlier turns), and no
//! human-input provider is installed over the default, so the agent can still
//! stop to ask its user a question.
//!
//! Analytics domain only — the start is workspace-scoped and not exposed to
//! bundles.
//!
//! Since depth agentic-4 (B3) the definition is an
//! `agentic_runtime::drivers::StartAnalytics`, the start the analytics driver
//! port takes, rather than an `agentic_pipeline::PipelineBuilder`: the same
//! setters as fields, so this crate starts an ask without naming the pipeline.

use std::sync::Arc;

use agentic_runtime::drivers::StartAnalytics;
use agentic_runtime::platform::PlatformContext;
use uuid::Uuid;

/// The start of one ask. The caller adds the one thing that differs between
/// the two drives: the handler records the caller on the run it is about to
/// insert (`run_metadata`), a queued attempt names the run that already exists
/// (`existing_run`) and the runtime its row records (`recorded_runtime`).
/// Nothing else is set: the thinking mode is the default, and no human-input
/// provider is installed over the default.
pub(super) fn ask_pipeline(
    platform: Arc<dyn PlatformContext>,
    project_id: Uuid,
    question: &str,
    thread_id: Option<Uuid>,
    agent_id: &str,
) -> StartAnalytics {
    let mut start = StartAnalytics::new(platform, agent_id, question);
    start.workspace_id = project_id;
    start.thread_id = thread_id;
    start
}
