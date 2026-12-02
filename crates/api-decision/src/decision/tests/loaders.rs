//! The loaders' JSON and candidates, encoded and decoded.

use oxy_decision::{Candidate, Override};
use serde_json::{Value, json};

use super::super::codec;
use super::spec;

#[test]
fn current_parameters_with_override_decodes() {
    let spec = spec();
    let answer = json!({
        "values": { "ship_qty": 75, "express": true, "mode": "air" },
        "overrides": [{ "entity": "B0-1", "parameter": "mode", "value": "sea" }],
    });
    let got = codec::current_parameters_from_json(&spec, &answer).unwrap();
    let values = Candidate::from([
        ("ship_qty".to_string(), 75.0),
        ("express".to_string(), 1.0),
        ("mode".to_string(), 1.0),
    ]);
    assert_eq!(got.values, Some(values.clone()));
    assert_eq!(
        got.overrides,
        vec![Override {
            entity: "B0-1".into(),
            parameter: "mode".into(),
            value: 0.0
        }]
    );
    assert_eq!(
        codec::current_parameters_from_json(&spec, &Value::Null)
            .unwrap()
            .values,
        None
    );
    // And a candidate goes back to the form it came in.
    let back = codec::decode_candidate(&spec, &values).unwrap();
    assert_eq!(
        Value::Object(back.clone()),
        json!({ "ship_qty": 75, "express": true, "mode": "air" })
    );
    assert_eq!(codec::encode_candidate(&spec, &back).unwrap(), values);
}

/// `entity_values`: each entity's own live value of a per-entity parameter, encoded as
/// overrides are; a bad one is named under its own key.
#[test]
fn current_parameters_entity_values_decode() {
    let spec = spec();
    let answer = json!({
        "values": { "ship_qty": 75 },
        "entity_values": [{ "entity": "A", "parameter": "ship_qty", "value": 120 }],
    });
    let got = codec::current_parameters_from_json(&spec, &answer).unwrap();
    assert!(got.overrides.is_empty());
    assert_eq!(
        got.entity_live,
        vec![Override {
            entity: "A".into(),
            parameter: "ship_qty".into(),
            value: 120.0
        }]
    );
    let bad =
        json!({ "entity_values": [{ "entity": "A", "parameter": "ship_qty", "value": "x" }] });
    let e = codec::current_parameters_from_json(&spec, &bad).unwrap_err();
    assert!(e.contains("entity_values[0]"), "{e}");
}

#[test]
fn wrong_parameter_type_is_named() {
    let spec = spec();
    let cases = [
        (json!({ "values": { "ship_qty": "five" } }), "`ship_qty`"),
        (json!({ "values": { "ship_qty": 2.5 } }), "`ship_qty`"),
        (json!({ "values": { "express": 1 } }), "`express`"),
        (json!({ "values": { "mode": "rail" } }), "`rail`"),
        (json!({ "values": { "nope": 1 } }), "`nope`"),
        (
            json!({ "overrides": [{ "entity": "A", "parameter": "express", "value": "yes" }] }),
            "`express`",
        ),
    ];
    for (answer, named) in cases {
        let e = codec::current_parameters_from_json(&spec, &answer).unwrap_err();
        assert!(e.contains(named), "{answer}: {e}");
    }
}

#[test]
fn initial_state_decodes_per_entity_and_names_what_is_missing() {
    let spec = spec();
    let entities = vec!["A".to_string(), "B".to_string()];
    let answer = json!({
        "state": { "warehouse": [100, 200], "fba_stock": [4, 5] },
        "attributes": { "fragile": [true, false] },
        "history": { "sold": [[1, 2], [3]] },
    });
    let got = codec::initial_state_from_json(&spec, &entities, &answer).unwrap();
    assert_eq!(got.state.get("fba_stock"), Some(&[4.0, 5.0][..]));
    assert_eq!(got.attributes.get("fragile"), Some(&[1.0, 0.0][..]));
    assert_eq!(got.history["sold"], vec![vec![1.0, 2.0], vec![3.0]]);
    let missing = json!({ "state": { "warehouse": [1, 2] } });
    let e = codec::initial_state_from_json(&spec, &entities, &missing).unwrap_err();
    assert!(e.contains("fba_stock"), "{e}");
    let short = json!({ "state": { "warehouse": [1], "fba_stock": [1, 2] } });
    let e = codec::initial_state_from_json(&spec, &entities, &short).unwrap_err();
    assert!(e.contains("state.warehouse"), "{e}");
}
