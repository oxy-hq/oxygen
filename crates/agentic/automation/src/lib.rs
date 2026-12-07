pub mod airway_admission;
pub mod completion_policy;
pub mod config;
pub mod error;
pub mod extension;
pub mod hash;
/// Preview-scoped names live in `agentic-runtime`, so a crate below the
/// domains (the preview queue, `oxy-previews`) can scope a ref without
/// depending on this one. Re-exported at their old path.
pub use agentic_core::preview_names;
pub mod ports;
pub(crate) mod render;
pub mod resolve;
pub mod runner;
pub mod semantic_bridge;
pub mod step_decider;
pub mod step_executor;
pub mod step_hash;
pub mod step_orchestrator;
/// The automation kinds' task payloads (`workflow_step`, `workflow_decision`),
/// stored through the core shims (domain AC0a part 2).
pub mod task;
pub mod variables;
pub mod workspace;

#[cfg(test)]
mod fixture_parse_tests;
#[cfg(test)]
mod task_schema_tests;
#[cfg(test)]
mod workspace_forwarding_tests;

// Re-export the shared semantic helpers so existing call sites
// (`agentic_automation::semantic::*`,
// `agentic_automation::refresh_key_cache::*`) keep working after the
// extraction into `agentic-semantic`. The rollup reads are not here: they are
// `agentic_connector::rollup` since domain R6, which a step reaches through
// `ports::RollupReads`.
/// The rollup-manifest port a host hands the compile (domain R6 part 2).
pub use oxy_airlayer_compat::query::RollupManifests;
pub use oxy_airlayer_compat::query::compile as semantic;
pub use oxy_airlayer_compat::query::refresh_key_cache;

pub use agentic_core::workspace_host::{ContextRoot, WorkspaceReadError};
pub use airway_admission::AirwayAdmissionResolver;
pub use completion_policy::{AutomationCompletionPolicy, AutomationDelegationResolver};
pub use config::AutomationConfig;
pub use error::AutomationError;
pub use extension::AutomationMigrator;
pub use ports::StepPorts;
pub use resolve::{build_subrun_steps, resolve_sub_automations};
pub use runner::OxyAutomationRunner;
pub use step_decider::{AutomationDecider, AutomationDecision};
pub use step_executor::{extract_automation_steps, run_automation_step};
pub use step_orchestrator::AutomationStepOrchestrator;
pub use workspace::WorkspaceContext;

// ── Back-compat aliases (Procedures/Workflows → Automations rename) ───────────
// The canonical types above are now `Automation*`. These aliases keep the old
// `Workflow*` / `OxyProcedureRunner` names resolving for external callers
// (`agentic-pipeline`, `app`) and any other consumer during the deprecation
// window. `extension::WorkflowRunState` has its own alias in that module.
pub use completion_policy::AutomationCompletionPolicy as WorkflowCompletionPolicy;
pub use completion_policy::AutomationDelegationResolver as WorkflowDelegationResolver;
pub use config::AutomationConfig as WorkflowConfig;
pub use error::AutomationError as WorkflowError;
pub use extension::AutomationMigrator as WorkflowMigrator;
pub use runner::OxyAutomationRunner as OxyProcedureRunner;
pub use step_decider::{
    AutomationDecider as WorkflowDecider, AutomationDecision as WorkflowDecision,
};
pub use step_orchestrator::AutomationStepOrchestrator as WorkflowStepOrchestrator;

/// `source_type` to register this domain under in the runtime event registry.
/// Used by the SSE layer to look up the right processor for a run's events.
/// Defined in `agentic-runtime` (`automation_run::SOURCE_TYPE`), beside the
/// run rows it tags, so the preview queue can seed an automation run without
/// depending on this crate; re-exported here at its old path.
pub use agentic_core::automation_runs::SOURCE_TYPE;

/// Build a [`DomainHandler`] for registering workflow events with the
/// runtime's [`EventRegistry`].
///
/// Automation events (`subrun_started`, `subrun_step_started`,
/// `subrun_step_completed`, `subrun_step_cache_hit`,
/// `subrun_completed`) are emitted directly as `(event_type, payload)`
/// JSON pairs by the decider — no transformation needed. The processor is
/// a passthrough that preserves both fields verbatim.
pub fn event_handler() -> agentic_core::event_registry::DomainHandler {
    use agentic_core::event_registry::{DomainHandler, RowProcessor};
    use std::sync::Arc;

    let processor: RowProcessor =
        Arc::new(|event_type, payload| Some(vec![(event_type.to_string(), payload.clone())]));

    DomainHandler {
        processor,
        // Automations have no LLM tool/state summaries — the diagram is the UI.
        summary_fn: Arc::new(|_| None),
        tool_summary_fn: Arc::new(|_, _| None),
        // Automation events are independent — no StepEnd metadata accumulation.
        should_accumulate: Some(Arc::new(|_| false)),
    }
}
