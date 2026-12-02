//! The automation run's vocabulary below the domains: the `source_type` its
//! `agentic_runs` rows carry, the error a run's start and snapshot return,
//! and the public validator of a workflow ref.
//!
//! They moved down from `agentic-automation` (`SOURCE_TYPE`) and
//! `agentic-pipeline` (`automation_run::{AutomationRunError,
//! validate_automation_ref}`) so the workspace-preview queue (`oxy-previews`)
//! can seed a preview automation run without depending on either. Both crates
//! re-export them at their old paths.

use sea_orm::DbErr;

/// The `source_type` an automation run's `agentic_runs` row carries. Moved to
/// `agentic_core::automation_runs` (domain R7); kept at this path, and
/// re-exported as `agentic_automation::SOURCE_TYPE`.
pub use agentic_core::automation_runs::SOURCE_TYPE;

/// Errors from starting, snapshotting or inlining an automation run
/// (`agentic_pipeline::automation_run::{start_automation_run,
/// get_automation_snapshot, run_inline_automation}`).
#[derive(Debug, thiserror::Error)]
pub enum AutomationRunError {
    #[error("database: {0}")]
    Db(#[from] DbErr),
    #[error("run not found")]
    NotFound,
    #[error("inline automation: {0}")]
    Inline(String),
    /// Client-supplied `StartAutomationRequest` failed validation. HTTP
    /// callers should map this to `400 Bad Request` with the message — the
    /// content is shaped for end-user display.
    #[error("invalid request: {0}")]
    InvalidInput(String),
}

/// The public validator of a workflow ref: non-empty, relative to the
/// workspace, no `..` segment, and not carrying the reserved preview prefix.
/// The rule is `agentic_core::automation_runs::check_workflow_ref` (domain R7);
/// its refusal is [`AutomationRunError::InvalidInput`], word for word.
pub fn validate_automation_ref(workflow_ref: &str) -> Result<(), AutomationRunError> {
    agentic_core::automation_runs::check_workflow_ref(workflow_ref)
        .map_err(AutomationRunError::InvalidInput)
}
