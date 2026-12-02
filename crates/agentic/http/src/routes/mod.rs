//! Route handlers:
//!   POST   /runs           — create a run, start pipeline in background
//!   GET    /runs/:id/events — SSE stream (live + postgres catch-up)
//!   POST   /runs/:id/answer — deliver user answer to a suspended run

use serde::{Deserialize, Serialize};

use crate::sse;

// ── Request / response types ──────────────────────────────────────────────────

pub use agentic_runtime::thinking_mode::ThinkingMode;

#[derive(Deserialize)]
pub struct CreateRunRequest {
    pub agent_id: String,
    pub question: String,
    pub thread_id: Option<String>,
    #[serde(default)]
    pub domain: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub thinking_mode: ThinkingMode,
    /// The removed onboarding flow's context, accepted only so an old client's
    /// onboarding start gets 410. Any JSON shape deserialises; only its
    /// presence is read, and a start that carries one is refused as a Builder
    /// start.
    #[serde(default)]
    pub onboarding_context: Option<serde_json::Value>,
    /// When true, the run's questions are answered "accept" without
    /// suspending for human input.
    #[serde(default)]
    pub auto_accept: bool,
}

#[derive(Serialize)]
pub struct CreateRunResponse {
    pub run_id: String,
    pub thread_id: Option<String>,
}

#[derive(Deserialize)]
pub struct AnswerRequest {
    pub answer: String,
}

#[derive(Deserialize)]
pub struct RunIdPath {
    id: String,
}

#[derive(Deserialize)]
pub struct ThreadIdPath {
    thread_id: String,
}

#[derive(Serialize)]
pub struct RunSummary {
    pub run_id: String,
    pub status: String,
    pub agent_id: String,
    pub question: String,
    pub answer: Option<String>,
    pub error_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_events: Option<Vec<sse::UiEvent>>,
}

pub mod airway;
pub mod airway_not_servable;
pub mod automation;
pub mod notify;
pub mod results;
pub mod run;
mod run_scope;
pub mod thread;

pub use airway::{
    airway_backfill_ranges, airway_coverage, airway_resource_cursors, airway_resume,
    backfill_airway, cancel_airway_run, chunked_backfill, create_airway_run,
    list_runs_for_pipeline, reset_airway_cursors, reset_airway_schema,
};
pub use automation::{
    cancel_automation_run, create_automation_run, get_automation_file, get_automation_run,
    latest_run_for_thread, list_automation_files, list_runs_for_automation,
};
pub use notify::request_run_notice;
pub use results::get_result_page;
pub use run::{
    UpdateThinkingModeRequest, answer_run, cancel_run, create_run, stream_events,
    update_thinking_mode,
};
pub use thread::{get_run_by_thread, list_runs_by_thread};
