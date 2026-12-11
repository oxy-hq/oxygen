//! DE-14: a run reads the compiled row, which may have been compiled by a newer binary
//! (a rollback, or a rolling deploy where an older pod claims the run). A key this binary
//! does not know must not fail every run of the decision; the compile stays strict
//! (`oxy_decision::file::parse_file`).

use serde_json::{Value, json};
use uuid::Uuid;

use super::super::definition::{from_rows, hash_json};

const FILE: &str = r#"
name: stored
module: functions/stored.decision.ts
entities: { topic: t, key: k }
horizon: { step: day, length: 6 }
scenarios: 8
seed: 3
inputs: { d: { source: custom } }
state: { level: number }
policies: [{ export: p }]
parameters:
  schema: stored.control.yml
  search:
    spend: { max: 50 }
outputs: [x]
business_logic: ["x = min(d, level);  level -= x"]
metrics: { m: { sum: "x" } }
goal: { maximize: "p50(m)" }
"#;

const CONTROL: &str = r#"
parameters:
  spend: { type: number, min: 0, max: 100, step: 10, default: 20 }
"#;

fn row(yaml: &str) -> Value {
    serde_yaml::from_str(yaml).unwrap()
}

/// The order keys are found in follows the row's key order, which is not the point.
fn sorted(keys: &[String]) -> Vec<&str> {
    let mut keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

/// The stored rows as a newer binary compiled them: an unknown key at the top, inside a
/// nested block, inside a parameter's narrowing, and in the control schema (at its top and
/// inside an internally tagged `ParameterSpec`).
pub(super) fn newer() -> (Value, Value) {
    let mut def = row(FILE);
    def["explain"] = json!({ "level": "full" });
    def["goal"]["tolerance"] = json!(0.01);
    def["parameters"]["search"]["spend"]["prior"] = json!("uniform");
    let mut control = row(CONTROL);
    control["owner"] = json!("ops");
    control["parameters"]["spend"]["unit"] = json!("usd");
    (def, control)
}

#[test]
fn a_stored_spec_with_keys_this_binary_does_not_know_still_loads() {
    let (def, control) = newer();
    let loaded = from_rows(Uuid::nil(), "stored", &def, Some(control))
        .unwrap_or_else(|e| panic!("a newer compile's row must load: {e}"));
    let plain = from_rows(Uuid::nil(), "stored", &row(FILE), Some(row(CONTROL))).unwrap();
    assert_eq!(loaded.spec, plain.spec, "the keys it knows read the same");
    assert_eq!(
        sorted(&loaded.ignored_keys),
        [
            "control.owner",
            "control.parameters.spend.unit",
            "explain",
            "goal.tolerance",
            "parameters.search.spend.prior",
        ]
    );
    assert!(plain.ignored_keys.is_empty());
    // A row read whole pins its own hash, as before.
    assert_eq!(plain.spec_hash, hash_json(&row(FILE)));
    // What pins the run covers the keys it dropped (`pin_spec`).
    assert_ne!(loaded.spec_hash, plain.spec_hash);
}

/// A key only a newer binary knows inside a causal edge (read by a hand-written reader) and
/// inside a lever file's entry is dropped too.
#[test]
fn keys_inside_a_causal_edge_and_a_lever_file_are_dropped_too() {
    let mut def = row(FILE);
    def["causal"] = json!({ "e": {
        "driver": "outputs.x", "affects": "d", "lag": 1, "form": "add",
        "source": "assumed", "coefficient": 0.5 } });
    let plain = from_rows(Uuid::nil(), "stored", &def, Some(row(CONTROL)));
    let plain = plain.unwrap_or_else(|e| panic!("the edge fixture must load: {e}"));
    def["causal"]["e"]["decay"] = json!(0.9);
    let levers = json!({ "version": 1, "levers": {
        "spend": { "type": "number", "min": 0, "max": 100, "step": 10, "default": 20,
                   "scale": "log" } } });
    let loaded = from_rows(Uuid::nil(), "stored", &def, Some(levers)).unwrap();
    assert_eq!(loaded.spec.causal, plain.spec.causal);
    assert_eq!(
        sorted(&loaded.ignored_keys),
        ["causal.e.decay", "control.levers.spend.scale"]
    );
}

/// Anything other than an unknown key still fails the run, as the compile would.
#[test]
fn a_stored_spec_that_is_wrong_in_another_way_still_fails() {
    let mut def = row(FILE);
    def["scenarios"] = json!("many");
    let e = from_rows(Uuid::nil(), "stored", &def, Some(row(CONTROL))).unwrap_err();
    assert!(e.contains("is invalid"), "{e}");
}
