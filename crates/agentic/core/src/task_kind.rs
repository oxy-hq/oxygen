//! [`TaskKind`], the key a queued task is dispatched by (domain AC0a).
//!
//! A worker no longer matches a closed enum to pick what runs a task. It reads
//! the task's kind and asks a registry (`agentic_core::task_executor::TaskRegistry`)
//! for the executor registered under it; a kind nobody registered fails the
//! task. The kind is the `type` tag the task is already stored under in
//! `agentic_task_queue.spec`, so naming it changes no stored byte: see
//! `task_kind_wire_tests.rs` for the fixtures that pin each stored form.
//!
//! Two levels, on purpose. A `custom` task carries its own inner `kind`
//! (`preagg_cycle`, `app_function`, …) and is dispatched a second time by the
//! host's `CustomTaskRegistry`. Folding the inner kinds into this namespace
//! would route a `custom` row whose inner kind happens to equal a top-level tag
//! (`airway`, say) to the wrong executor instead of failing it, as it fails
//! today.
//!
//! The `source_type` a task's run is stamped with is a second stored contract
//! and is NOT the kind: it depends on the payload (`__builder__` agents,
//! `from_git` compiles) and several kinds share one (`workflow` for an
//! automation and its decisions). [`TaskSpec::source_type`] keeps that mapping
//! here, beside the type it reads, so the orchestrator never spells a variant.

use std::borrow::Cow;
use std::fmt;

use crate::delegation::TaskSpec;

/// The key a queued task is dispatched by: its stored `type` tag.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaskKind(Cow<'static, str>);

impl TaskKind {
    /// `TaskSpec::Agent`: start a fresh agent run.
    pub const AGENT: TaskKind = TaskKind::from_static("agent");
    /// `TaskSpec::Automation`. The tag stays `workflow` (stored contract).
    pub const AUTOMATION: TaskKind = TaskKind::from_static("workflow");
    /// `TaskSpec::Resume`: resume a suspended run with an answer.
    pub const RESUME: TaskKind = TaskKind::from_static("resume");
    /// `TaskSpec::AutomationStep`. The tag stays `workflow_step`.
    pub const AUTOMATION_STEP: TaskKind = TaskKind::from_static("workflow_step");
    /// `TaskSpec::AutomationDecision`. The tag stays `workflow_decision`.
    pub const AUTOMATION_DECISION: TaskKind = TaskKind::from_static("workflow_decision");
    /// `TaskSpec::Custom`, dispatched again by its inner `kind`.
    pub const CUSTOM: TaskKind = TaskKind::from_static("custom");
    /// `TaskSpec::Airway`: one airway ELT pipeline run.
    pub const AIRWAY: TaskKind = TaskKind::from_static("airway");
    /// `TaskSpec::Compile`: one compile-boundary revision.
    pub const COMPILE: TaskKind = TaskKind::from_static("compile");

    /// Every kind a [`TaskSpec`] can carry today. A process that drains the
    /// queue registers an executor for each (the pipeline's
    /// `executor::task_registry`), and its test holds it to this list.
    pub const ALL: [TaskKind; 8] = [
        TaskKind::AGENT,
        TaskKind::AUTOMATION,
        TaskKind::RESUME,
        TaskKind::AUTOMATION_STEP,
        TaskKind::AUTOMATION_DECISION,
        TaskKind::CUSTOM,
        TaskKind::AIRWAY,
        TaskKind::COMPILE,
    ];

    /// A kind spelled by a `'static` string.
    pub const fn from_static(kind: &'static str) -> Self {
        Self(Cow::Borrowed(kind))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&'static str> for TaskKind {
    fn from(kind: &'static str) -> Self {
        Self::from_static(kind)
    }
}

impl From<String> for TaskKind {
    fn from(kind: String) -> Self {
        Self(Cow::Owned(kind))
    }
}

impl fmt::Display for TaskKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The `source_type` a compile run is stamped with.
///
/// Named because it is load-bearing outside this crate: the driver gate that
/// stops a worker claiming compiles it cannot run matches on this exact string
/// (`agentic_pipeline::recovery::may_drive`), as does the test that pins it.
///
/// This does NOT make a rename safe by itself — `&'static str` and a literal
/// are the same type, so a site left spelled out still compiles and silently
/// disarms the gate. What it buys is one definition on the production path
/// instead of four.
pub const COMPILE_SOURCE_TYPE: &str = "compile";

/// The `source_type` of a compile that fetches its commit instead of reading
/// a working copy (`TaskSpec::Compile { from_git: true }`).
///
/// A separate kind, not a flag on [`COMPILE_SOURCE_TYPE`], because selection
/// matches on `source_type` and nothing else: a worker declines `compile`,
/// which needs a checkout it does not have, and must not decline this.
pub const COMPILE_GIT_SOURCE_TYPE: &str = "compile_git";

/// The `source_type` an airway pipeline run is stamped with.
///
/// Named for the same reason as [`COMPILE_SOURCE_TYPE`], and used by the
/// mirror-image gate: `compile` is declined by nodes that *cannot* run it,
/// `airway` is declined by the `ide` node that *can* — so that a memory-heavy
/// pipeline lands on a worker instead of the IDE singleton. See
/// `oxy-server`'s `drivers::drive_policy::drive_policy_for`.
///
/// Same caveat: this does not make a rename safe on its own, since a
/// hand-spelled literal still compiles and silently disarms the gate. It buys
/// one definition on the production path. It matches
/// `agentic_airway::SOURCE_TYPE`, inlined to keep this crate a leaf.
pub const AIRWAY_SOURCE_TYPE: &str = "airway";

/// The `source_type` (and `Custom` kind) of an Airdynamic world's score run
/// (`oxy_api_airdynamic::score_task`).
///
/// Spelled here so the pipeline's root-retry opt-in can name it without
/// depending on the surface that queues it: a score run's policy retries a
/// failure its text marks retryable (a busy lease, a world not compiled yet).
pub const AIRDYNAMIC_SCORE_SOURCE_TYPE: &str = "airdynamic_score";

/// The `source_type` (and `Custom` kind) of an Airdynamic record command
/// (`oxy_api_airdynamic::record_task`): a forecast Oxygen's own producers queue for the one
/// writer. Spelled here for the same reason as [`AIRDYNAMIC_SCORE_SOURCE_TYPE`]: the pipeline's
/// root-retry opt-in names it, and its policy retries a failure its text marks retryable.
pub const AIRDYNAMIC_RECORD_SOURCE_TYPE: &str = "airdynamic_record";

/// The `source_type` (and `Custom` kind) of an Airdynamic build's replay gate
/// (`oxy_api_airdynamic::gate_task`): a publish queues it for the build it points staging at.
/// Spelled here for the same reason as [`AIRDYNAMIC_SCORE_SOURCE_TYPE`]: the pipeline's
/// root-retry opt-in names it, and its policy retries a failure its text marks retryable.
pub const AIRDYNAMIC_GATE_SOURCE_TYPE: &str = "airdynamic_gate";

/// The `source_type` (and `Custom` kind) of an anomaly monitor's forecast history backfill
/// (`oxy_metric_monitoring::backfill`): the monitor refit at past origins, recorded through
/// `airdynamic_record`. Spelled here for the same reason as [`AIRDYNAMIC_SCORE_SOURCE_TYPE`]:
/// the pipeline's root-retry opt-in names it, and its policy retries a failure its text marks
/// retryable.
pub const METRIC_MONITOR_BACKFILL_SOURCE_TYPE: &str = "metric_monitor_backfill";

/// The agent id the removed builder copilot ran under; its runs are stamped
/// `builder` so recovery can refuse them by name.
const BUILDER_AGENT_ID: &str = "__builder__";

impl TaskSpec {
    /// The kind this task is dispatched by: its stored `type` tag.
    pub fn kind(&self) -> TaskKind {
        match self {
            TaskSpec::Agent { .. } => TaskKind::AGENT,
            TaskSpec::Automation { .. } => TaskKind::AUTOMATION,
            TaskSpec::Resume { .. } => TaskKind::RESUME,
            TaskSpec::AutomationStep { .. } => TaskKind::AUTOMATION_STEP,
            TaskSpec::AutomationDecision { .. } => TaskKind::AUTOMATION_DECISION,
            TaskSpec::Custom { .. } => TaskKind::CUSTOM,
            TaskSpec::Airway { .. } => TaskKind::AIRWAY,
            TaskSpec::Compile { .. } => TaskKind::COMPILE,
        }
    }

    /// The `source_type` this task's run is stamped with.
    ///
    /// A stored contract of its own: drive policies, the root retry gate,
    /// worker metrics and the `spec_kind` of lifecycle events all match on
    /// it. Moved here unchanged from the coordinator's `source_type_for_spec`.
    pub fn source_type(&self) -> String {
        match self {
            TaskSpec::Agent { agent_id, .. } => {
                if agent_id == BUILDER_AGENT_ID {
                    "builder".to_string()
                } else {
                    "analytics".to_string()
                }
            }
            TaskSpec::Automation { .. } => "workflow".to_string(),
            TaskSpec::AutomationStep { .. } => "workflow_step".to_string(),
            TaskSpec::AutomationDecision { .. } => "workflow".to_string(),
            TaskSpec::Resume { .. } => "analytics".to_string(),
            TaskSpec::Airway { .. } => AIRWAY_SOURCE_TYPE.to_string(),
            TaskSpec::Compile { from_git: true, .. } => COMPILE_GIT_SOURCE_TYPE.to_string(),
            TaskSpec::Compile { .. } => COMPILE_SOURCE_TYPE.to_string(),
            TaskSpec::Custom { kind, .. } => kind.clone(),
        }
    }

    /// Short human-readable label for a chained spec, used only in the
    /// coordinator's log line when reassigning a chained task fails. Moved
    /// here unchanged from the coordinator's `chain_label`.
    pub fn chain_label(&self) -> &'static str {
        match self {
            TaskSpec::Agent { .. } => "Agent (chain)",
            TaskSpec::Automation { .. } => "Automation (chain)",
            TaskSpec::AutomationDecision { .. } => "AutomationDecision (chain)",
            TaskSpec::AutomationStep { .. } => "AutomationStep (chain)",
            TaskSpec::Resume { .. } => "Resume (chain)",
            TaskSpec::Custom { .. } => "Custom (chain)",
            TaskSpec::Airway { .. } => "Airway (chain)",
            TaskSpec::Compile { .. } => "Compile (chain)",
        }
    }
}

#[cfg(test)]
#[path = "task_kind_wire_tests.rs"]
mod wire_tests;
