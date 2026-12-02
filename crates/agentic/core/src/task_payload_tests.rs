//! The payload door: what it refuses, and that what it writes is the shim's
//! own stored form.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::*;

/// A payload over the `custom` stored form, which every build reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct CustomProbe {
    kind: String,
    payload: Value,
}

impl TaskPayload for CustomProbe {
    const KIND: TaskKind = TaskKind::CUSTOM;
}

/// The same fields claimed for a kind whose stored form has other keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct MiskeyedProbe {
    kind: String,
    payload: Value,
}

impl TaskPayload for MiskeyedProbe {
    const KIND: TaskKind = TaskKind::RESUME;
}

#[derive(Debug, Serialize, Deserialize)]
struct TaggedProbe {
    r#type: String,
}

impl TaskPayload for TaggedProbe {
    const KIND: TaskKind = TaskKind::CUSTOM;
}

#[derive(Debug, Serialize, Deserialize)]
struct ScalarProbe(u32);

impl TaskPayload for ScalarProbe {
    const KIND: TaskKind = TaskKind::CUSTOM;
}

fn probe() -> CustomProbe {
    CustomProbe {
        kind: "preagg_cycle".into(),
        payload: json!({ "workspace_id": "w" }),
    }
}

#[test]
fn a_payload_writes_its_shims_stored_form_byte_for_byte() {
    let spec = TaskSpec::from_payload(&probe()).unwrap();
    assert!(matches!(spec, TaskSpec::Custom { .. }));
    assert_eq!(spec.kind(), TaskKind::CUSTOM);
    // The string, not the value: the tag first, then the fields in order.
    assert_eq!(
        serde_json::to_string(&spec).unwrap(),
        r#"{"type":"custom","kind":"preagg_cycle","payload":{"workspace_id":"w"}}"#
    );
}

#[test]
fn a_stored_task_decodes_into_its_payload_and_back() {
    let stored = json!({
        "type": "custom",
        "kind": "preagg_cycle",
        "payload": { "workspace_id": "w" },
    });
    let spec: TaskSpec = serde_json::from_value(stored.clone()).unwrap();
    let payload: CustomProbe = spec.decode().unwrap();
    assert_eq!(payload, probe());
    let rewritten = TaskSpec::from_payload(&payload).unwrap();
    assert_eq!(serde_json::to_value(&rewritten).unwrap(), stored);
}

#[test]
fn a_task_of_another_kind_is_refused() {
    let spec = TaskSpec::Airway {
        pipeline_ref: "p.airway.yml".into(),
        variables: None,
        resources: Vec::new(),
        backfill_from: None,
        backfill_to: None,
        contract_policy: None,
        environment: None,
    };
    let err = spec.decode::<CustomProbe>().unwrap_err();
    assert!(
        matches!(&err, PayloadError::WrongKind { expected, found }
            if *expected == TaskKind::CUSTOM && *found == TaskKind::AIRWAY),
        "{err}"
    );
}

#[test]
fn a_payload_that_is_not_its_kinds_stored_form_is_refused_at_enqueue() {
    let err = TaskSpec::from_payload(&MiskeyedProbe {
        kind: "x".into(),
        payload: json!({}),
    })
    .unwrap_err();
    assert!(matches!(err, PayloadError::Encode { .. }), "{err}");
}

#[test]
fn a_payload_may_not_name_the_tag() {
    let err = TaskSpec::from_payload(&TaggedProbe {
        r#type: "agent".into(),
    })
    .unwrap_err();
    assert!(matches!(err, PayloadError::TagTaken(_)), "{err}");
}

#[test]
fn a_payload_must_be_an_object() {
    let err = TaskSpec::from_payload(&ScalarProbe(1)).unwrap_err();
    assert!(matches!(err, PayloadError::NotAnObject(_)), "{err}");
}

/// A stored form the payload type does not accept fails; it does not decode
/// to a default.
#[test]
fn a_stored_form_the_payload_rejects_is_an_error() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Stricter {
        kind: String,
        payload: Value,
        required_elsewhere: String,
    }
    impl TaskPayload for Stricter {
        const KIND: TaskKind = TaskKind::CUSTOM;
    }
    let spec = TaskSpec::from_payload(&probe()).unwrap();
    let err = spec.decode::<Stricter>().unwrap_err();
    assert!(matches!(err, PayloadError::Decode { .. }), "{err}");
}
