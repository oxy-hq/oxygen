//! What an automation run's reads return: its snapshot and its history row.
//! Out of `agentic_pipeline::automation_run` (depth agentic-4, B1), which
//! re-exports both at their old paths.

use serde::Serialize;
use serde_json::Value;

/// Snapshot of an automation run: the platform-side run record plus the
/// agentic-automation state row, flattened for serialization.
#[derive(Debug, Clone, Serialize)]
pub struct AutomationRunSnapshot {
    pub run_id: String,
    pub workflow_ref: Option<String>,
    pub status: String,
    pub error_message: Option<String>,
    pub answer: Option<String>,
    pub current_step: usize,
    pub total_steps: usize,
    pub results: serde_json::Map<String, Value>,
    pub step_hashes: serde_json::Map<String, Value>,
    pub retry_from_run_id: Option<String>,
    pub cache_enabled: bool,
}

/// One row in the run-history dropdown.
#[derive(Debug, Clone, Serialize)]
pub struct AutomationRunSummary {
    pub run_id: String,
    pub status: String,
    pub created_at: chrono::DateTime<chrono::FixedOffset>,
    pub updated_at: chrono::DateTime<chrono::FixedOffset>,
}
