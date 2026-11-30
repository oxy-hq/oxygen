//! A queued memory merge's vocabulary: its kind, its request and what it did.
//! Out of `agentic_pipeline::queued_run::memory_merge` (depth agentic-4, B1),
//! which re-exports each at its old path; the merge itself asks a model and
//! stays there, behind `crate::drivers::AnalyticsRuns::memory_merge`.

use agentic_runtime::react::{MergeReport, NoteOwner};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The task kind and the run's `source_type`.
pub const MEMORY_MERGE_KIND: &str = "react_memory_merge";

/// What a merge task carries: whose notes, which agent's model, and the run
/// whose requester the task runs as.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryMergeRequest {
    pub workspace_id: Uuid,
    pub user_id: Uuid,
    pub agent_id: String,
    pub source_run_id: String,
}

impl MemoryMergeRequest {
    pub fn owner(&self) -> NoteOwner {
        NoteOwner {
            workspace_id: self.workspace_id,
            user_id: self.user_id,
        }
    }
}

/// What a merge task did.
#[derive(Debug)]
pub enum MergeOutcome {
    Merged(MergeReport),
    /// The notes fit the prompt: no model call.
    Fit,
    /// A run changed a note the plan replaced: nothing written.
    Changed,
    /// The org's `react_memory` flag is off now: nothing done.
    Off,
}

impl MergeOutcome {
    /// The task's answer: counts and usage, no note text.
    pub fn summary(&self) -> serde_json::Value {
        match self {
            Self::Merged(r) => serde_json::json!({
                "merged": true, "before": r.before, "after": r.after,
                "output_tokens": r.usage.output_tokens, "cost_usd": r.usage.cost_usd,
            }),
            Self::Fit => serde_json::json!({ "merged": false, "reason": "fits" }),
            Self::Changed => serde_json::json!({ "merged": false, "reason": "changed" }),
            Self::Off => serde_json::json!({ "merged": false, "reason": "flag off" }),
        }
    }
}
