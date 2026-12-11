use oxy_decision::file::{parse_file, resolve};
use serde_json::json;

use super::*;

const FILE: &str = r#"
name: joint
module: functions/joint.decision.ts
entities: { topic: t, key: k }
horizon: { step: day, length: 6 }
scenarios: 8
seed: 3
inputs: { d: { source: custom } }
state: { level: number }
policies: [{ export: p }]
parameters:
  spend: { type: number, min: 0, max: 100, step: 10, default: 50 }
  cover: { type: int, min: 1, max: 7, default: 3 }
  cap: { type: number, min: 0, max: 10, step: 1, default: 5 }
per_entity: [spend, cover]
outputs: [x]
business_logic: ["x = min(d, level);  level -= x"]
metrics: { m: { sum: "x" } }
goal: { maximize: "p50(m)" }
"#;

/// `ads` lists the decision and owns `spend` and `cap`; `reorder` lists it and owns `cover`.
fn file() -> (Vec<Listing>, DecisionSpec) {
    let f = parse_file(FILE).unwrap();
    let spec = resolve(&f, None).unwrap();
    let apps = vec![
        Listing {
            app: "ads".into(),
            levers: vec!["spend".into(), "cap".into()],
        },
        Listing {
            app: "reorder".into(),
            levers: vec!["cover".into()],
        },
    ];
    (apps, spec)
}

fn live(entity: &str, parameter: &str, value: Value) -> LiveValue {
    LiveValue {
        entity: entity.into(),
        parameter: parameter.into(),
        value,
        owner_app: "ads".into(),
        updated_at: None,
    }
}

/// The loader's own rows win; a stored row fills what it did not answer; a parameter the
/// spec no longer has is skipped.
#[test]
fn stored_rows_fill_what_the_loader_did_not_answer() {
    let (f, spec) = file();
    let mut current = json!({
        "values": { "spend": 50 },
        "entity_values": [{ "entity": "a", "parameter": "spend", "value": 70 }]
    });
    let rows = [
        live("a", "spend", json!(20)),
        live("b", "spend", json!(30)),
        live("b", "gone", json!(1)),
        // `cover` is `reorder`'s: a row `ads` wrote for it is not read.
        live("b", "cover", json!(5)),
        // `cap` is not `per_entity`: a stored row for it would refuse the run, so none is read.
        live("b", "cap", json!(4)),
        // Outside `spend`'s bounds (narrowed since the write, say): a run would refuse it.
        live("c", "spend", json!(500)),
    ];
    fold(&f, &spec, &mut current, &rows);
    assert_eq!(
        current["entity_values"],
        json!([
            { "entity": "a", "parameter": "spend", "value": 70 },
            { "entity": "b", "parameter": "spend", "value": 30 }
        ])
    );
    let mut none = Value::Null;
    fold(&f, &spec, &mut none, &rows[1..2]);
    assert_eq!(
        none,
        json!({ "entity_values": [{ "entity": "b", "parameter": "spend", "value": 30 }] })
    );
    let mut untouched = Value::Null;
    fold(&f, &spec, &mut untouched, &[]);
    assert!(untouched.is_null());
}

/// An app writes only the levers it owns: `spend` is `ads`'s, `cover` `reorder`'s, and a
/// lever no app lists is no one's.
#[test]
fn an_app_writes_only_its_own_levers() {
    let (f, spec) = file();
    let w = |app: &str, parameter: &str, value: Value| LiveWrite {
        app: app.into(),
        values: vec![LiveRow {
            entity: "a".into(),
            parameter: parameter.into(),
            value,
        }],
    };
    let all = EntityScope::All;
    let rows = check(&f, &spec, &all, &w("ads", "spend", json!(40))).unwrap();
    assert_eq!(rows[0].owner_app, "ads");
    check(&f, &spec, &all, &w("reorder", "cover", json!(4))).unwrap();
    let err = check(&f, &spec, &all, &w("reorder", "spend", json!(40))).unwrap_err();
    assert!(err.contains("owned by app `ads`, not `reorder`"), "{err}");
    let err = check(&f, &spec, &all, &w("ads", "nope", json!(1))).unwrap_err();
    assert!(err.contains("`nope` is not a parameter"), "{err}");
    let err = check(&f, &spec, &all, &w("ads", "spend", json!("lots"))).unwrap_err();
    assert!(err.contains("entity `a`"), "{err}");
    let err = check(&f[..1], &spec, &all, &w("reorder", "cover", json!(4))).unwrap_err();
    assert!(err.contains("`cover` is owned by no app"), "{err}");
    assert!(err.contains("decisions.joint"), "{err}");
}

/// What a run would refuse is refused at the write: a lever that is not `per_entity`, and a
/// value outside the lever's bounds. Stored, either would fail every later run.
#[test]
fn a_write_the_engine_would_refuse_is_refused() {
    let (f, spec) = file();
    let w = |parameter: &str, value: Value| LiveWrite {
        app: "ads".into(),
        values: vec![LiveRow {
            entity: "a".into(),
            parameter: parameter.into(),
            value,
        }],
    };
    let all = EntityScope::All;
    let err = check(&f, &spec, &all, &w("cap", json!(4))).unwrap_err();
    assert!(err.contains("not `per_entity`"), "{err}");
    let err = check(&f, &spec, &all, &w("spend", json!(500))).unwrap_err();
    assert!(err.contains("outside [0, 100]"), "{err}");
    check(&f, &spec, &all, &w("spend", json!(100))).unwrap();
}

/// A caller narrowed by reach writes only their own entities; one whose entities are not
/// bound to the registry writes none.
#[test]
fn a_narrowed_caller_writes_only_entities_in_reach() {
    let (f, spec) = file();
    let w = LiveWrite {
        app: "ads".into(),
        values: ["a", "b"]
            .map(|e| LiveRow {
                entity: e.into(),
                parameter: "spend".into(),
                value: json!(40),
            })
            .into(),
    };
    let within = EntityScope::Within(["a".to_string()].into());
    let err = check(&f, &spec, &within, &w).unwrap_err();
    assert!(err.contains("entity `b` is outside your reach"), "{err}");
    assert!(!err.contains("entity `a`"), "{err}");
    let err = check(&f, &spec, &EntityScope::Unbound, &w).unwrap_err();
    assert!(err.contains("entity `a` is outside your reach"), "{err}");
}

/// A stored hand override joins the loader's `overrides`, for any lever its writer owns
/// (`per_entity` or not, inside the bounds or not: an override is exempt from both, as the
/// engine treats it). The loader's own override wins, and one for an entity outside the
/// run is dropped, since the engine refuses an override it cannot place.
#[test]
fn stored_overrides_join_the_loaders_overrides() {
    let (f, spec) = file();
    let entities = ["a".to_string(), "b".to_string()];
    let mut current = json!({
        "values": { "spend": 50 },
        "overrides": [{ "entity": "a", "parameter": "spend", "value": 10 }]
    });
    let rows = [
        live("a", "spend", json!(20)),
        live("b", "spend", json!(500)),
        live("b", "cap", json!(4)),
        live("gone", "spend", json!(30)),
        live("b", "nope", json!(1)),
        // `cover` is `reorder`'s: a row `ads` wrote for it is not read.
        live("b", "cover", json!(5)),
        // Not a whole number: the engine would refuse it.
        LiveValue {
            owner_app: "reorder".into(),
            ..live("a", "cover", json!(2.5))
        },
    ];
    fold_overrides(&f, &spec, &entities, &mut current, &rows);
    assert_eq!(
        current["overrides"],
        json!([
            { "entity": "a", "parameter": "spend", "value": 10 },
            { "entity": "b", "parameter": "spend", "value": 500 },
            { "entity": "b", "parameter": "cap", "value": 4 }
        ])
    );
    // A stored value and a stored override for one key: both are kept, and the engine
    // applies the override last.
    assert_eq!(current["entity_values"], Value::Null);
    let mut none = Value::Null;
    fold_overrides(&f, &spec, &entities, &mut none, &[]);
    assert!(none.is_null());
}

/// Whether a run reads the store at all: only when some lever is owned by an app (a
/// decision whose listing names no levers has nothing a stored row could fill).
#[test]
fn a_decision_with_no_owned_lever_never_reads_the_store() {
    let (f, spec) = file();
    assert!(reads_store(&f, &spec));
    let unowned: Vec<Listing> = f
        .iter()
        .map(|l| Listing {
            app: l.app.clone(),
            levers: vec![],
        })
        .collect();
    assert!(!reads_store(&unowned, &spec));
}
