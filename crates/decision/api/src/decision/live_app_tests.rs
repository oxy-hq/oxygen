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

/// `ads` owns `spend` and `cap`; `reorder` owns `cover`.
fn file() -> (Vec<Listing>, DecisionSpec) {
    let spec = resolve(&parse_file(FILE).unwrap(), None).unwrap();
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

fn write(body: serde_json::Value) -> AppWrite {
    serde_json::from_value(body).unwrap()
}

/// Values are held to what a run would accept (the route's own check); overrides only to
/// what the engine can encode, on any lever the app owns.
#[test]
fn an_app_writes_values_and_overrides_of_its_own_levers() {
    let (f, spec) = file();
    let w = write(json!({
        "values": [{ "entity": "a", "parameter": "spend", "value": 40 }],
        "overrides": [
            { "entity": "a", "parameter": "spend", "value": 500 },
            { "entity": "b", "parameter": "cap", "value": 4 }
        ]
    }));
    let c = check_app_write(&f, &spec, "ads", &w).unwrap();
    assert_eq!(c.values.len(), 1);
    assert_eq!(c.values[0].owner_app, "ads");
    assert_eq!(
        (c.overrides.iter())
            .map(|o| (o.entity.as_str(), o.parameter.as_str()))
            .collect::<Vec<_>>(),
        [("a", "spend"), ("b", "cap")]
    );
    assert!(c.overrides.iter().all(|o| o.owner_app == "ads"));

    let err = check_app_write(
        &f,
        &spec,
        "ads",
        &write(json!({
            "values": [{ "entity": "a", "parameter": "cap", "value": 4 }],
            "overrides": [
                { "entity": "a", "parameter": "cover", "value": 2 },
                { "entity": "a", "parameter": "nope", "value": 2 },
                { "entity": "", "parameter": "spend", "value": 2 }
            ]
        })),
    )
    .unwrap_err();
    assert!(err.contains("not `per_entity`"), "{err}");
    assert!(
        err.contains("overrides[0]: `cover` is owned by app `reorder`, not `ads`"),
        "{err}"
    );
    assert!(
        err.contains("overrides[1]: `nope` is not a parameter"),
        "{err}"
    );
    assert!(err.contains("overrides[2].entity is empty"), "{err}");
}

/// An override must still be a value of its lever's type: the engine refuses a fractional
/// int, so storing one would fail every later run.
#[test]
fn an_override_the_engine_cannot_place_is_refused() {
    let (f, spec) = file();
    let w = write(json!({
        "overrides": [{ "entity": "a", "parameter": "cover", "value": 2.5 }]
    }));
    let err = check_app_write(&f, &spec, "reorder", &w).unwrap_err();
    assert!(err.contains("overrides[0] (entity `a`)"), "{err}");
    assert!(err.contains("whole number"), "{err}");
}

/// An app removes rows of its own levers only, and says once per key what it wants: a key
/// both written and removed in one call is refused.
#[test]
fn an_app_removes_only_rows_of_its_own_levers() {
    let (f, spec) = file();
    let c = check_app_write(
        &f,
        &spec,
        "ads",
        &write(json!({
            "remove": {
                "values": [{ "entity": "a", "parameter": "spend" }],
                "overrides": [{ "entity": "b", "parameter": "gone" }]
            }
        })),
    )
    .unwrap();
    assert_eq!(c.remove_values, [("a".to_string(), "spend".to_string())]);
    // A lever removed from the file leaves rows its writer may still clear.
    assert_eq!(c.remove_overrides, [("b".to_string(), "gone".to_string())]);

    let err = check_app_write(
        &f,
        &spec,
        "ads",
        &write(json!({
            "remove": { "overrides": [{ "entity": "a", "parameter": "cover" }] }
        })),
    )
    .unwrap_err();
    assert!(
        err.contains("remove.overrides[0]: `cover` is owned by app `reorder`"),
        "{err}"
    );

    let err = check_app_write(
        &f,
        &spec,
        "ads",
        &write(json!({
            "values": [{ "entity": "a", "parameter": "spend", "value": 40 }],
            "remove": { "values": [{ "entity": "a", "parameter": "spend" }] }
        })),
    )
    .unwrap_err();
    assert!(err.contains("both written and removed"), "{err}");
}

/// A misspelt key is refused rather than ignored, so a write never silently does less.
#[test]
fn an_unknown_key_is_refused() {
    let bad = serde_json::from_value::<AppWrite>(json!({ "value": [] }));
    assert!(bad.is_err());
    let bad = serde_json::from_value::<AppWrite>(json!({ "remove": { "override": [] } }));
    assert!(bad.is_err());
}

/// At most [`MAX_ROWS`] rows in one call, writes and removals together.
#[test]
fn a_write_is_capped() {
    let (f, spec) = file();
    let rows: Vec<_> = (0..=MAX_ROWS)
        .map(|i| json!({ "entity": format!("e{i}"), "parameter": "spend" }))
        .collect();
    let err = check_app_write(
        &f,
        &spec,
        "ads",
        &write(json!({ "remove": { "values": rows } })),
    )
    .unwrap_err();
    assert!(err.contains(&format!("at most {MAX_ROWS}")), "{err}");
}

/// The read is every stored row of the decision, values and overrides apart, with who
/// wrote each and when.
#[test]
fn the_read_names_each_rows_writer_and_time() {
    let at = chrono::DateTime::parse_from_rfc3339("2026-11-22T01:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let row = LiveValue {
        entity: "a".into(),
        parameter: "cover".into(),
        value: json!(5),
        owner_app: "reorder".into(),
        updated_at: Some(at),
    };
    let read = render(std::slice::from_ref(&row), std::slice::from_ref(&row));
    assert_eq!(
        read,
        json!({
            "values": [{ "entity": "a", "parameter": "cover", "value": 5, "app": "reorder",
                         "updatedAt": "2026-11-22T01:00:00Z" }],
            "overrides": [{ "entity": "a", "parameter": "cover", "value": 5, "app": "reorder",
                            "updatedAt": "2026-11-22T01:00:00Z" }]
        })
    );
}
