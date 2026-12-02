//! [`AirwayTaskSpec`], the airway kind's payload: what a queued airway run
//! carries (domain AC0a part 2, `internal-docs/task-spec-registry.md` step 3).
//!
//! The fields belong to this domain, not to `agentic-core`: the facade's
//! writer (`agentic_pipeline::airway_run`) builds one and stores it with
//! [`AirwayTaskSpec::into_task_spec`], and the executor's `airway` route reads
//! it back with [`AirwayTaskSpec::from_task_spec`]. Both go through
//! `TaskSpec::Airway`, which stays in core as the deserialization shim
//! (`agentic_core::task_payload`), and the fields below carry the shim's keys
//! and serde attributes one for one. So a row either build queued is one the
//! other reads, the `airway_spec` an automation tunnels through a delegation
//! (a serialized `TaskSpec`) is unchanged, and `task_wire_tests.rs` pins every
//! stored form both ways.
//!
//! The automation domain still builds the shim for its airway steps
//! (`agentic_automation::step_decider`, `step_orchestrator`): a domain may not
//! name a sibling domain's types, so that writer moves with a delegation port.

use agentic_core::delegation::TaskSpec;
use agentic_core::task_kind::TaskKind;
use agentic_core::task_payload::{PayloadError, TaskPayload};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Kinds whose airway source reads `backfill_start` / `backfill_end`.
///
/// Lives here, in the crate every oxy crate enters airway through, because two
/// callers decide by it: the executor's backfill window
/// (`agentic_pipeline::executor`, which re-exports it under its old path) and a
/// workspace preview's sample policy ([`crate::preview`]). One list, so the two
/// cannot disagree about which sources take a window.
///
/// Adding a kind here is only half the job — the source builder in
/// [`crate::source_factory`] has to parse the pair and hand it to the
/// connector, or the window is accepted and silently ignored there.
pub const WINDOWED_BACKFILL_KINDS: [&str; 3] = ["toast", "quickbooks", "sp_api"];

/// One queued airway run.
///
/// Field for field, and attribute for attribute, the stored `airway` task.
/// Reordering, renaming or re-attributing a field changes the stored bytes;
/// the wire tests fail first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AirwayTaskSpec {
    /// Path or identifier for the pipeline spec, loaded and parsed into an
    /// [`crate::AirwayPipelineSpec`] at the worker.
    pub pipeline_ref: String,
    /// Variables to render into the YAML at run time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables: Option<Value>,
    /// Subset of resources to run (empty = whole spec), used by "retry failed
    /// tables". Old rows without the key decode to empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<String>,
    /// Bounded-backfill window `[from, to)` as RFC3339 strings, applied to the
    /// date-windowed sources ([`WINDOWED_BACKFILL_KINDS`] is the list that
    /// decides). `None` = normal run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backfill_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backfill_to: Option<String>,
    /// Contract policy for this run; `None` = airway's default. Carried as a
    /// string and parsed at the worker ([`crate::AirwayAdmission`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_policy: Option<String>,
    /// Vendor environment for this run; `None` = airway's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
}

impl TaskPayload for AirwayTaskSpec {
    const KIND: TaskKind = TaskKind::AIRWAY;
}

impl AirwayTaskSpec {
    /// Build a new airway task spec.
    pub fn new(pipeline_ref: impl Into<String>) -> Self {
        Self {
            pipeline_ref: pipeline_ref.into(),
            variables: None,
            resources: Vec::new(),
            backfill_from: None,
            backfill_to: None,
            contract_policy: None,
            environment: None,
        }
    }

    /// Attach variables that will be rendered into the pipeline YAML
    /// at run time.
    pub fn with_variables(mut self, variables: Value) -> Self {
        self.variables = Some(variables);
        self
    }

    /// Restrict the run to a subset of resources (e.g. retry failed tables).
    pub fn with_resources(mut self, resources: Vec<String>) -> Self {
        self.resources = resources;
        self
    }

    /// Attach the admission policies this run should be checked under.
    /// Either may be `None`, which takes airway's default.
    pub fn with_admission(
        mut self,
        contract_policy: Option<String>,
        environment: Option<String>,
    ) -> Self {
        self.contract_policy = contract_policy;
        self.environment = environment;
        self
    }

    /// The stored task for this run, through the `TaskSpec::Airway` shim.
    pub fn into_task_spec(self) -> Result<TaskSpec, PayloadError> {
        TaskSpec::from_payload(&self)
    }

    /// Inverse of [`AirwayTaskSpec::into_task_spec`]. Refuses a task of
    /// another kind and a stored form that is not an airway run's, so the
    /// executor fails that task with the reason instead of running anything.
    pub fn from_task_spec(spec: &TaskSpec) -> Result<Self, PayloadError> {
        spec.decode()
    }
}

#[cfg(test)]
#[path = "task_wire_tests.rs"]
mod wire_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_through_task_spec() {
        let spec = AirwayTaskSpec::new("pipelines/shopify.airway.yml")
            .with_variables(serde_json::json!({"since": "2026-01-01"}));
        let runtime_spec = spec.into_task_spec().expect("an airway run stores");

        let back = AirwayTaskSpec::from_task_spec(&runtime_spec).expect("airway variant");
        assert_eq!(back.pipeline_ref, "pipelines/shopify.airway.yml");
        assert_eq!(
            back.variables.as_ref().and_then(|v| v.get("since")),
            Some(&serde_json::json!("2026-01-01")),
        );
    }

    #[test]
    fn rejects_non_airway_variant() {
        let other = TaskSpec::Agent {
            agent_id: "x".to_string(),
            question: "q".to_string(),
            extra: None,
        };
        assert!(matches!(
            AirwayTaskSpec::from_task_spec(&other),
            Err(PayloadError::WrongKind { .. })
        ));
    }

    #[test]
    fn admission_strings_round_trip_through_task_spec() {
        let spec = AirwayTaskSpec::new("pipelines/toast_pos.airway.yml").with_admission(
            Some("require_declared".to_string()),
            Some("sandbox".to_string()),
        );
        let back = AirwayTaskSpec::from_task_spec(&spec.into_task_spec().expect("stores"))
            .expect("airway variant");
        assert_eq!(back.contract_policy.as_deref(), Some("require_declared"));
        assert_eq!(back.environment.as_deref(), Some("sandbox"));
    }

    /// Rows queued before this change carry neither key. They must decode to
    /// `None` — which `AirwayAdmission::from_strings` reads as the permissive
    /// production default — rather than failing to deserialize and wedging
    /// every in-flight run at upgrade time.
    #[test]
    fn a_row_queued_without_the_new_keys_still_decodes() {
        let legacy = serde_json::json!({
            "type": "airway",
            "pipeline_ref": "pipelines/toast_pos.airway.yml"
        });
        let spec: TaskSpec = serde_json::from_value(legacy).expect("legacy row must decode");
        let airway = AirwayTaskSpec::from_task_spec(&spec).expect("airway variant");
        assert_eq!(airway.contract_policy, None);
        assert_eq!(airway.environment, None);
    }
}
