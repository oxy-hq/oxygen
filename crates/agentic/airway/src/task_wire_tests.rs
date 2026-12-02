//! Wire compatibility of [`AirwayTaskSpec`] with the stored `airway` task.
//!
//! The stored form is `agentic-core`'s `task_kind_wire_tests.rs` airway
//! fixture, copied (it is `#[cfg(test)]` there), with every presence
//! combination of its optional keys. Each must decode into an
//! [`AirwayTaskSpec`] and be written back as exactly the same bytes, so a row
//! either build queued is one the other reads, with the kind and the
//! `source_type` drive policies key on.

use serde_json::{Value, json};

use agentic_core::task_kind::AIRWAY_SOURCE_TYPE;

use super::*;

fn full() -> (Value, &'static [&'static str]) {
    (
        json!({
            "type": "airway",
            "pipeline_ref": "toast.airway.yml",
            "variables": { "store": "a" },
            "resources": ["orders", "checks"],
            "backfill_from": "2026-01-01T00:00:00Z",
            "backfill_to": "2026-02-01T00:00:00Z",
            "contract_policy": "require_declared",
            "environment": "sandbox",
        }),
        &[
            "variables",
            "resources",
            "backfill_from",
            "backfill_to",
            "contract_policy",
            "environment",
        ],
    )
}

/// Every subset of `optional` removed from `full`, `full` itself included,
/// the keys left in their stored order. Rebuilt rather than removed from:
/// with `preserve_order`, `Map::remove` swaps the last key into the gap, and
/// these tests compare bytes.
fn every_presence_combination(full: &Value, optional: &[&str]) -> Vec<Value> {
    let fields = full.as_object().expect("a stored spec is an object");
    for key in optional {
        assert!(fields.contains_key(*key), "fixture lacks optional `{key}`");
    }
    (0u32..(1 << optional.len()))
        .map(|mask| {
            let dropped = |key: &str| {
                optional
                    .iter()
                    .enumerate()
                    .any(|(bit, k)| *k == key && mask & (1 << bit) != 0)
            };
            Value::Object(
                fields
                    .iter()
                    .filter(|(key, _)| !dropped(key.as_str()))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn every_stored_airway_run_decodes_and_is_written_back_byte_for_byte() {
    let (full, optional) = full();
    let mut checked = 0;
    for stored in every_presence_combination(&full, optional) {
        let shim: TaskSpec = serde_json::from_value(stored.clone())
            .unwrap_or_else(|e| panic!("stored form no longer parses: {e}\n{stored}"));
        let task = AirwayTaskSpec::from_task_spec(&shim)
            .unwrap_or_else(|e| panic!("stored form does not decode: {e}\n{stored}"));
        let written = task.into_task_spec().expect("a decoded run is storable");
        // Bytes, not values: `serde_json` keeps insertion order here, and the
        // stored form is the shim's own serialization.
        assert_eq!(
            serde_json::to_string(&written).unwrap(),
            stored.to_string(),
            "the stored shape changed"
        );
        assert_eq!(written.kind(), TaskKind::AIRWAY);
        assert_eq!(written.source_type(), AIRWAY_SOURCE_TYPE);
        checked += 1;
    }
    assert_eq!(checked, 64);
}

/// What the facade's writer queues for a plain run and for a retry of the
/// failed tables, spelled out as the stored JSON; the previous build reads
/// each as its own variant.
#[test]
fn what_the_writer_queues_is_the_stored_form() {
    let cases = [
        (
            AirwayTaskSpec::new("pipelines/toast.airway.yml"),
            r#"{"type":"airway","pipeline_ref":"pipelines/toast.airway.yml"}"#,
        ),
        (
            AirwayTaskSpec::new("pipelines/toast.airway.yml")
                .with_resources(vec!["orders".into()])
                .with_admission(Some("permissive".into()), Some("production".into())),
            r#"{"type":"airway","pipeline_ref":"pipelines/toast.airway.yml","resources":["orders"],"contract_policy":"permissive","environment":"production"}"#,
        ),
    ];
    for (task, stored) in cases {
        let spec = task.clone().into_task_spec().unwrap();
        assert_eq!(serde_json::to_string(&spec).unwrap(), stored);
        assert!(matches!(
            serde_json::from_str::<TaskSpec>(stored).unwrap(),
            TaskSpec::Airway { .. }
        ));
        assert_eq!(AirwayTaskSpec::from_task_spec(&spec).unwrap(), task);
    }
}

/// The `airway_spec` an automation tunnels through a delegation's context is
/// a whole serialized `TaskSpec`; it reads back as the same payload.
#[test]
fn a_tunnelled_airway_spec_decodes() {
    let tunnelled = json!({
        "type": "airway",
        "pipeline_ref": "pipelines/toast_pos.airway.yml",
        "resources": ["orders"],
    });
    let spec: TaskSpec = serde_json::from_value(tunnelled).unwrap();
    let task = AirwayTaskSpec::from_task_spec(&spec).unwrap();
    assert_eq!(task.pipeline_ref, "pipelines/toast_pos.airway.yml");
    assert_eq!(task.resources, vec!["orders".to_string()]);
}
