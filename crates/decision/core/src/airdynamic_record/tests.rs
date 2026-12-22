//! The commands a recording run's detail becomes. Which runs record, the policy they are
//! queued with and their routing into a world are pinned in `oxy-api-decision`'s
//! `airdynamic_record` tests.

use std::collections::BTreeMap;

use oxy_airdynamic_wire::command::{At, Dist};
use oxy_airdynamic_wire::world::Step;
use uuid::Uuid;

use super::{RunFacts, commands, config_hash};
use crate::{DecisionSpec, DetailRow, parse};

const SPEC: &str = r#"
name: restock
module: restock.decision.ts
entities: { topic: skus, key: sku }
horizon: { step: day, length: 3 }
scenarios: 4
seed: 7
inputs: { demand: { source: custom } }
state: { x: number }
policies: [{ export: restockPolicy }]
parameters:
  ship_qty: { type: int, min: 0, max: 8, default: 0 }
outputs: [units, cost]
metrics:
  lost: { sum: "cost" }
goal:
  minimize: "p50(lost)"
"#;

fn spec() -> DecisionSpec {
    parse(&format!("record_forecasts: true\n{SPEC}")).expect("the fixture parses")
}

/// `entities.key` (`sku`) qualified against the `skus` topic's view, as the run's
/// `EntityLister::key_member` hands it to the run.
const MEMBER: &str = "exp_sku_days.sku";

fn facts() -> RunFacts {
    RunFacts {
        workspace_id: Uuid::from_u128(7),
        decision_name: "restock".into(),
        issued_at_us: 1_796_100_000_000_000,
        spec_hash: "spec-hash".into(),
        module_hash: "a".repeat(64),
        current_parameters_hash: "b".repeat(64),
    }
}

/// One detail row with the default quantiles' keys.
fn row(candidate: usize, entity: &str, t: usize, field: &str, p: [Option<f64>; 3]) -> DetailRow {
    DetailRow {
        candidate,
        entity: entity.into(),
        t,
        field: field.into(),
        quantiles: BTreeMap::from([
            ("p5".to_string(), p[0]),
            ("p50".to_string(), p[1]),
            ("p95".to_string(), p[2]),
        ]),
    }
}

fn q(base: f64) -> [Option<f64>; 3] {
    [Some(base - 1.0), Some(base), Some(base + 1.0)]
}

#[test]
fn commands_keep_the_baseline_outputs_only() {
    let rows = vec![
        row(0, "A", 0, "state.x", q(1.0)),
        row(0, "A", 0, "outputs.units", q(10.0)),
        row(0, "A", 1, "outputs.cost", q(20.0)),
        row(1, "A", 0, "outputs.units", q(30.0)),
        row(1, "A", 1, "outputs.cost", q(40.0)),
    ];
    let cmds = commands(&facts(), &spec(), MEMBER, &rows);
    assert_eq!(cmds.len(), 1);
    let cmd = &cmds[0];
    assert_eq!(cmd.producer, "decision_restock");
    assert_eq!(cmd.model_version, "spec-hash", "R10: the spec is the model");
    assert_eq!(
        cmd.config_hash,
        config_hash(&"a".repeat(64), &"b".repeat(64))
    );
    assert_eq!(cmd.config_hash.len(), 32);
    assert_eq!(cmd.issued_at_us, facts().issued_at_us);
    assert_eq!(cmd.grain.step, Step::Day);
    assert_eq!(
        cmd.grain.timezone, None,
        "offsets match a world in any zone"
    );
    let got: Vec<(&str, &At, &Dist)> = (cmd.rows.iter())
        .map(|r| (r.series.as_str(), &r.at, &r.dist))
        .collect();
    let dist = |b: f64| Dist::Quantiles {
        levels: vec![0.05, 0.5, 0.95],
        q: vec![b - 1.0, b, b + 1.0],
    };
    assert_eq!(
        got,
        vec![
            ("cost", &At::Offset { k: 1 }, &dist(20.0)),
            ("units", &At::Offset { k: 0 }, &dist(10.0)),
        ]
    );
    for r in &cmd.rows {
        assert_eq!(
            r.dims,
            BTreeMap::from([(MEMBER.to_string(), "A".to_string())]),
            "the qualified member, not the bare `entities.key`"
        );
        assert_eq!(r.issued_at_us, None);
    }
}

#[test]
fn non_finite_outputs_are_dropped() {
    let rows = vec![
        row(0, "A", 0, "outputs.units", q(10.0)),
        row(0, "A", 1, "outputs.units", [Some(1.0), None, Some(3.0)]),
        row(
            0,
            "A",
            2,
            "outputs.units",
            [Some(1.0), Some(f64::NAN), Some(3.0)],
        ),
        row(
            0,
            "B",
            0,
            "outputs.units",
            [Some(5.0), Some(4.0), Some(6.0)],
        ),
    ];
    let cmds = commands(&facts(), &spec(), MEMBER, &rows);
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].rows.len(), 1, "only the whole, ordered row is kept");
    assert_eq!(cmds[0].rows[0].at, At::Offset { k: 0 });
    assert!(
        commands(&facts(), &spec(), MEMBER, &rows[1..]).is_empty(),
        "nothing to queue"
    );

    // Levels the router would refuse: every row is dropped, not sorted.
    let mut unordered = spec();
    unordered.quantiles = vec![0.5, 0.05, 0.95];
    assert!(commands(&facts(), &unordered, MEMBER, &rows).is_empty());
}

/// The rows of a command come ordered by series, then entity, then step, whatever order the
/// engine summarized them in (entity, step, field).
#[test]
fn command_rows_are_ordered_by_series_entity_and_step() {
    let rows = vec![
        row(0, "B", 0, "outputs.units", q(1.0)),
        row(0, "B", 0, "outputs.cost", q(2.0)),
        row(0, "B", 1, "outputs.units", q(3.0)),
        row(0, "B", 1, "outputs.cost", q(4.0)),
        row(0, "A", 1, "outputs.units", q(5.0)),
        row(0, "A", 1, "outputs.cost", q(6.0)),
        row(0, "A", 0, "outputs.units", q(7.0)),
        row(0, "A", 0, "outputs.cost", q(8.0)),
    ];
    let cmds = commands(&facts(), &spec(), MEMBER, &rows);
    let order: Vec<(String, String, At)> = (cmds[0].rows.iter())
        .map(|r| (r.series.clone(), r.dims[MEMBER].clone(), r.at.clone()))
        .collect();
    let at = |k| At::Offset { k };
    let want = |s: &str, e: &str, k| (s.to_string(), e.to_string(), at(k));
    assert_eq!(
        order,
        vec![
            want("cost", "A", 0),
            want("cost", "A", 1),
            want("cost", "B", 0),
            want("cost", "B", 1),
            want("units", "A", 0),
            want("units", "A", 1),
            want("units", "B", 0),
            want("units", "B", 1),
        ]
    );
}
