//! An analytics run started from the task queue: the sequence every executor
//! of one shares, and the vocabulary of a queued chat.
//!
//! Out of `agentic_pipeline::queued_run` (depth agentic-4, B0), which
//! re-exports every item here at its old path:
//!
//! - [`attempt`] and [`Settled`]: one claimed attempt, start to report, with
//!   [`admission`] (may this attempt start the run?) and [`heartbeat`] (the
//!   executing attempt's proof of life). The stamp the run is taken with is the
//!   analytics domain's, so it arrives as the required [`ExecutionStamp`] port.
//! - [`ChatStart`], [`QueuedAnalyticsRun`], [`CHAT_RUN_KIND`] and
//!   [`chat_run_spec`]: what a queued chat is seeded and rebuilt from.
//!
//! - [`ChatAdmission`] and [`AutomationAdmission`] (which starts go on the
//!   queue), [`started_on_the_queue`], [`held_by_the_queue`],
//!   [`close_if_never_claimed`], [`QueueChatError`] and [`memory_merge`]'s
//!   vocabulary (B1).
//!
//! What stays in pipeline names the pipeline or a domain: seeding the run
//! (it writes the analytics extension row), the agent check, the chat's
//! pipeline builder, and handing a started pipeline to the worker.

pub mod admission;
pub mod heartbeat;
pub mod memory_merge;
mod queue;
mod sequence;
mod stamp;

pub use admission::{INTERRUPTED_MESSAGE, step_aside};
pub use queue::{
    AutomationAdmission, ChatAdmission, QueueChatError, close_if_never_claimed, held_by_the_queue,
    started_on_the_queue,
};
pub use sequence::{Settled, attempt};
pub use stamp::{ExecutionStamp, RunExecution};

use agentic_core::delegation::TaskSpec;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::thinking_mode::ThinkingMode;

/// What `agentic_pipeline::queued_run::seed_queued_analytics_run` writes.
#[derive(Debug, Clone)]
pub struct QueuedAnalyticsRun {
    pub run_id: String,
    pub workspace_id: Uuid,
    pub agent_id: String,
    pub question: String,
    pub thread_id: Option<Uuid>,
    pub thinking_mode: ThinkingMode,
    /// Host keys for the run's `metadata`, merged under the pipeline's own as
    /// `PipelineBuilder::run_metadata` does — who asked, for instance.
    pub metadata: Map<String, Value>,
    /// The entry a driver claims. Its executor starts the pipeline on this run.
    pub spec: TaskSpec,
}

/// `TaskSpec::Custom` discriminator of a queued chat run (`/analytics`).
///
/// Not the run's `source_type`: a chat run is `analytics`, which is what its
/// stream, its thread history and a resume key on, and what the placement gate
/// (`drive_policy_for`) matches.
pub const CHAT_RUN_KIND: &str = "analytics_chat_run";

/// The spec a queued chat run is enqueued with. The payload is empty: the run
/// row is the payload ([`ChatStart::from_run`]).
pub fn chat_run_spec() -> TaskSpec {
    TaskSpec::Custom {
        kind: CHAT_RUN_KIND.to_string(),
        payload: serde_json::json!({}),
    }
}

/// What a chat run's pipeline is built from — one definition for the request
/// that starts one and the driver that claims one, so a queued chat is driven
/// the way the handler drives it: on its thread (a follow-up sees the earlier
/// turns), at its thinking mode, and with no human-input provider over the
/// default, so the agent can still stop to ask its user a question.
///
/// Only a plain chat is described here: an auto-accept chat stays with the
/// request that starts it (`agentic_pipeline::queued_run::ChatAdmission`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatStart {
    pub workspace_id: Uuid,
    pub agent_id: String,
    pub question: String,
    pub thread_id: Option<Uuid>,
    pub thinking_mode: ThinkingMode,
    /// The `runtime` the run row records ([`recorded_runtime`]); `None` for a
    /// chat a request is about to insert.
    pub recorded_runtime: Option<String>,
}

/// The `runtime` key a run row's metadata records: `react` when the run's
/// latest attempt ran react (stamped before any react row is written),
/// `fsm` when an opted-in agent's attempt ran the FSM, else absent. A driver
/// that read the row hands it to `agentic_pipeline::PipelineBuilder::recorded_runtime`,
/// so a start on a run that never ran react reads nothing more.
pub fn recorded_runtime(metadata: Option<&serde_json::Value>) -> Option<String> {
    let runtime = metadata?.get("runtime")?.as_str()?;
    Some(runtime.to_string())
}

impl ChatStart {
    /// The chat a run row describes, as `agentic_pipeline::queued_run::seed_queued_analytics_run` wrote it.
    pub fn from_run(run: &agentic_runtime::entity::run::Model) -> Result<Self, String> {
        let metadata = run.metadata.as_ref();
        let agent_id = metadata
            .and_then(|m| m.get("agent_id"))
            .and_then(|v| v.as_str())
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "the run names no agent".to_string())?;
        let thinking_mode = match metadata
            .and_then(|m| m.get("thinking_mode"))
            .and_then(|v| v.as_str())
        {
            Some("extended_thinking") => ThinkingMode::ExtendedThinking,
            _ => ThinkingMode::Auto,
        };
        Ok(Self {
            workspace_id: run.workspace_id,
            agent_id: agent_id.to_string(),
            question: run.question.clone(),
            thread_id: run.thread_id,
            thinking_mode,
            recorded_runtime: recorded_runtime(metadata),
        })
    }
}
