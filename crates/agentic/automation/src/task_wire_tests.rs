//! Wire compatibility of the automation payloads with the stored
//! `workflow_step` and `workflow_decision` tasks.
//!
//! The stored forms are `agentic-core`'s `task_kind_wire_tests.rs` fixtures
//! for the two kinds, copied (they are `#[cfg(test)]` there), with every
//! presence combination of their optional keys. Each must decode into its
//! payload and be written back, through the `From` impl and through
//! `TaskSpec::from_payload`, as exactly the same bytes, with the same kind and
//! `source_type`.

use agentic_core::task_payload::PayloadError;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;

fn step() -> Value {
    json!({
        "type": "workflow_step",
        "step_config": { "type": "execute_sql", "name": "load" },
        "render_context": { "prior": { "rows": 3 } },
        "workflow_context": { "workspace_path": "/w" },
    })
}

fn decision() -> Value {
    json!({
        "type": "workflow_decision",
        "run_id": "run-3",
        "pending_child_answer": {
            "child_task_id": "run-3.2",
            "step_index": 2,
            "step_name": "load",
            "status": "done",
            "answer": "ok",
        },
    })
}

/// `full` without `dropped`, the other keys left in their stored order.
fn without(full: &Value, dropped: &[&str]) -> Value {
    Value::Object(
        full.as_object()
            .expect("a stored spec is an object")
            .iter()
            .filter(|(key, _)| !dropped.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

/// `stored` decodes as `P`, and both ways of storing `P` write it back byte
/// for byte with the same kind and source type.
fn round_trips<P>(stored: &Value, source_type: &str)
where
    P: TaskPayload + Serialize + DeserializeOwned + Clone + Into<TaskSpec>,
{
    let shim: TaskSpec = serde_json::from_value(stored.clone())
        .unwrap_or_else(|e| panic!("stored form no longer parses: {e}\n{stored}"));
    let task: P = shim
        .decode()
        .unwrap_or_else(|e| panic!("stored form does not decode: {e}\n{stored}"));
    let through_door = TaskSpec::from_payload(&task).expect("a decoded task is storable");
    let through_from: TaskSpec = task.into();
    for written in [through_door, through_from] {
        assert_eq!(
            serde_json::to_string(&written).unwrap(),
            stored.to_string(),
            "the stored shape changed"
        );
        assert_eq!(written.kind(), P::KIND);
        assert_eq!(written.source_type(), source_type);
    }
}

#[test]
fn every_stored_step_and_decision_round_trips_byte_for_byte() {
    round_trips::<AutomationStepTask>(&step(), "workflow_step");
    round_trips::<AutomationDecisionTask>(&decision(), "workflow");
    round_trips::<AutomationDecisionTask>(
        &without(&decision(), &["pending_child_answer"]),
        "workflow",
    );
}

#[test]
fn each_payload_refuses_the_others_kind() {
    let step: TaskSpec = serde_json::from_value(step()).unwrap();
    let decision: TaskSpec = serde_json::from_value(decision()).unwrap();
    assert!(matches!(
        step.decode::<AutomationDecisionTask>(),
        Err(PayloadError::WrongKind { .. })
    ));
    assert!(matches!(
        decision.decode::<AutomationStepTask>(),
        Err(PayloadError::WrongKind { .. })
    ));
}

/// A stored step missing one of its three required keys does not decode: the
/// route fails the task with the reason rather than running a default.
#[test]
fn a_step_missing_a_required_key_does_not_parse() {
    for key in ["step_config", "render_context", "workflow_context"] {
        assert!(serde_json::from_value::<TaskSpec>(without(&step(), &[key])).is_err());
    }
}

/// The stored `workflow` task with every key: `agentic-core`'s fixture.
fn automation() -> Value {
    json!({
        "type": "workflow",
        "workflow_ref": "daily.automation.yml",
        "variables": { "region": "us" },
        "retry_from_run_id": "run-1",
        "cache_enabled": true,
        "body": { "name": "iter", "tasks": [] },
        "initial_render_context": { "schedules": { "value": 1, "index": 0 } },
    })
}

const AUTOMATION_OPTIONAL: [&str; 5] = [
    "variables",
    "retry_from_run_id",
    "cache_enabled",
    "body",
    "initial_render_context",
];

/// Every presence combination of the five optional keys: each decodes and
/// is written back byte for byte, through `From` and through `from_payload`.
#[test]
fn every_stored_automation_round_trips_byte_for_byte() {
    let mut checked = 0;
    for mask in 0u32..(1 << AUTOMATION_OPTIONAL.len()) {
        let dropped: Vec<&str> = AUTOMATION_OPTIONAL
            .iter()
            .enumerate()
            .filter(|(bit, _)| mask & (1 << bit) != 0)
            .map(|(_, key)| *key)
            .collect();
        round_trips::<AutomationTask>(&without(&automation(), &dropped), "workflow");
        checked += 1;
    }
    assert_eq!(checked, 32);
}

#[test]
fn an_automation_payload_refuses_another_kind() {
    let step: TaskSpec = serde_json::from_value(step()).unwrap();
    assert!(matches!(
        step.decode::<AutomationTask>(),
        Err(PayloadError::WrongKind { .. })
    ));
}
