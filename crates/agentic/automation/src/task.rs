//! The automation domain's task payloads (domain AC0a part 2,
//! `internal-docs/task-spec-registry.md` step 3): [`AutomationStepTask`] for
//! the `workflow_step` kind and [`AutomationDecisionTask`] for
//! `workflow_decision`.
//!
//! The fields belong to this domain, not to `agentic-core`. This crate's
//! writers (the step orchestrator, the completion policy's chain and tunnel
//! rebuild) build a payload and store it with `.into()`; the
//! pipeline's routes read it back with `TaskSpec::decode`
//! (`agentic_core::task_payload`). The `From` impls below are the one place
//! the domain names the shim variants: a field-for-field move the compiler
//! checks, so storing cannot fail. The variants stay in core as the
//! deserialization shims, and the fields below carry their keys and serde
//! attributes one for one, so a row either build queued is one the other
//! reads. `task_wire_tests.rs` pins every stored form both ways.
//!
//! What still builds the shims directly: the orchestrator in
//! `agentic-runtime` (the decision `coordinator/fanout.rs` chains when a child
//! finishes), which sits below this crate (AC0b); and the stateless decider's
//! step delegation (`step_decider`), left on the shim because
//! `AutomationDecider::decide` sits at its recorded ABC and the conversion
//! would cost it a call; it moves when `decide` is split.

use agentic_core::delegation::{ChildCompletion, TaskSpec};
use agentic_core::task_kind::TaskKind;
use agentic_core::task_payload::TaskPayload;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One automation step run on a worker (SQL, semantic query, …): the
/// `workflow_step` kind. The worker deserializes the config, builds a renderer
/// from the render context, executes the step, and returns its output as the
/// answer.
///
/// Field for field, and attribute for attribute, the stored `workflow_step`
/// task; the wire tests fail first on a change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationStepTask {
    /// The serialized step config (the task YAML parsed into JSON).
    pub step_config: Value,
    /// Accumulated render context from prior steps (`{{ step_name.field }}`).
    pub render_context: Value,
    /// Automation-level config (workspace path, database configs, globals).
    pub workflow_context: Value,
}

impl TaskPayload for AutomationStepTask {
    const KIND: TaskKind = TaskKind::AUTOMATION_STEP;
}

impl From<AutomationStepTask> for TaskSpec {
    fn from(task: AutomationStepTask) -> Self {
        let AutomationStepTask {
            step_config,
            render_context,
            workflow_context,
        } = task;
        TaskSpec::AutomationStep {
            step_config,
            render_context,
            workflow_context,
        }
    }
}

/// One stateless decision for an automation run: the `workflow_decision`
/// kind. The worker loads the run's state, folds in `pending_child_answer`,
/// decides the next action, persists it and exits.
///
/// Field for field, and attribute for attribute, the stored
/// `workflow_decision` task; the wire tests fail first on a change.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationDecisionTask {
    /// The automation run id (the key of its state row).
    pub run_id: String,
    /// The latest child completion to fold into the state before deciding.
    /// `None` on the initial decision and on an inline chain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_child_answer: Option<ChildCompletion>,
}

impl TaskPayload for AutomationDecisionTask {
    const KIND: TaskKind = TaskKind::AUTOMATION_DECISION;
}

impl From<AutomationDecisionTask> for TaskSpec {
    fn from(task: AutomationDecisionTask) -> Self {
        let AutomationDecisionTask {
            run_id,
            pending_child_answer,
        } = task;
        TaskSpec::AutomationDecision {
            run_id,
            pending_child_answer,
        }
    }
}

#[cfg(test)]
#[path = "task_wire_tests.rs"]
mod wire_tests;
