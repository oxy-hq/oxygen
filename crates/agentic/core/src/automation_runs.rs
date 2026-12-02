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

/// The `source_type` an automation run's `agentic_runs` row carries, and the
/// domain's key in the runtime event registry (the SSE layer looks up the
/// processor for a run's events by it). Moved down from
/// `agentic_runtime::automation_run` (domain R7), which re-exports it, as does
/// `agentic_automation::SOURCE_TYPE`.
pub const SOURCE_TYPE: &str = "workflow";

/// The public rule for a workflow ref: non-empty, relative to the workspace,
/// no `..` segment, and not carrying the reserved preview prefix. The refusal
/// is the message a caller shows (`agentic_runtime::automation_run::
/// validate_automation_ref` wraps it as `AutomationRunError::InvalidInput`).
/// Moved down from there (domain R7) so the preview queue checks a ref
/// without the runtime.
pub fn check_workflow_ref(workflow_ref: &str) -> Result<(), String> {
    if workflow_ref.is_empty() {
        return Err("workflow_ref is empty".into());
    }
    // `preview:<run_id>:<ref>` is what a workspace-preview run's root task
    // carries, and only `seed_preview_automation_run` writes one. From any other
    // caller it would be a forged preview run — or, on a pod that knows
    // previews, a request to be driven like one.
    if crate::preview_names::is_scoped(workflow_ref) {
        return Err(format!(
            "workflow_ref {workflow_ref:?} uses the reserved `{}` prefix",
            crate::preview_names::PREVIEW_PREFIX
        ));
    }
    let candidate = std::path::Path::new(workflow_ref);
    if candidate.is_absolute() {
        return Err(format!(
            "workflow_ref {workflow_ref:?} must be relative to the workspace"
        ));
    }
    if candidate
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(format!(
            "workflow_ref {workflow_ref:?} must not contain `..` segments"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod workflow_ref_tests {
    use super::check_workflow_ref;

    /// What the rule refuses, and what it lets through.
    #[test]
    fn the_rule_refuses_empty_absolute_parent_and_scoped_refs() {
        for bad in [
            "",
            "/abs.procedure.yml",
            "../x.procedure.yml",
            "a/../../x.yml",
            "preview:r:x.yml",
        ] {
            assert!(check_workflow_ref(bad).is_err(), "{bad:?} passed");
        }
        for good in ["x.procedure.yml", "dir/x.automation.yml"] {
            assert_eq!(check_workflow_ref(good), Ok(()), "{good:?} refused");
        }
        assert_eq!(check_workflow_ref("").unwrap_err(), "workflow_ref is empty");
    }
}
