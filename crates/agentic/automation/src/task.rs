//! The automation domain's task payloads (domain AC0a part 2 and AC0b,
//! `internal-docs/task-spec-registry.md` step 3): [`AutomationTask`] for the
//! `workflow` kind, [`AutomationStepTask`] for `workflow_step` and
//! [`AutomationDecisionTask`] for `workflow_decision`.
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
//!
//! For `workflow` the same holds of the decider's sub-automation delegation,
//! and the shim is still built below or beside this crate by agentic-runtime
//! (the default `DelegationResolver` in `agentic_core::completion_policy`,
//! `automation_seed.rs`), `oxy-previews` (`queue/run/automation_seed.rs`) and
//! agentic-pipeline's inline runner and recovery (`automation_run.rs`,
//! `recovery/root_entry.rs`), none of which this PR moves.

use agentic_core::delegation::{ChildCompletion, TaskSpec};
use agentic_core::task_kind::TaskKind;
use agentic_core::task_payload::TaskPayload;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[inline]
fn is_false(b: &bool) -> bool {
    !*b
}

/// One automation run: the `workflow` kind (the tag stays `workflow`, a
/// stored contract).
///
/// Field for field, and attribute for attribute, the stored `workflow` task;
/// the wire tests fail first on a change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationTask {
    /// The automation file to run (or a sentinel such as
    /// `__inline_workflow__` when [`Self::body`] carries it).
    pub workflow_ref: String,
    /// Variables to render into the automation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variables: Option<Value>,
    /// Prior run whose step results a "resume only unchanged steps" retry may
    /// reuse; absent for a fresh run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_from_run_id: Option<String>,
    /// Opt-in for hash-based step skipping; only then is
    /// [`Self::retry_from_run_id`] consulted.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cache_enabled: bool,
    /// An inline automation body, used instead of resolving `workflow_ref`
    /// (a `loop_sequential` iteration fanned out as a sub-automation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    /// The render context seeded onto that sub-automation's state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_render_context: Option<Value>,
}

impl TaskPayload for AutomationTask {
    const KIND: TaskKind = TaskKind::AUTOMATION;
}

impl From<AutomationTask> for TaskSpec {
    fn from(task: AutomationTask) -> Self {
        let AutomationTask {
            workflow_ref,
            variables,
            retry_from_run_id,
            cache_enabled,
            body,
            initial_render_context,
        } = task;
        TaskSpec::Automation {
            workflow_ref,
            variables,
            retry_from_run_id,
            cache_enabled,
            body,
            initial_render_context,
        }
    }
}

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
