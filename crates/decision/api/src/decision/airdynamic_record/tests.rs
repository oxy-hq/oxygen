//! Decision runs as an Airdynamic producer: which runs record, and the policy and timezone
//! their commands are queued with. The commands a run's detail becomes are pinned beside
//! `commands` in `oxy-decision`; the enqueue through the executor in the integration group's
//! `airdynamic_record`.

use std::collections::BTreeMap;

use chrono::{TimeZone, Utc};
use oxy_airdynamic::prediction::route::route_command;
use oxy_airdynamic_wire::command::{
    RECORD_BACKOFF_INITIAL_MS, RECORD_BACKOFF_MAX_MS, RECORD_MAX_RETRIES, RECORD_RETRYABLE,
};
use oxy_airdynamic_wire::world::parse_world;
use oxy_decision::airdynamic_record::{RunFacts, commands};
use oxy_decision::{DecisionSpec, DetailRow, parse};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{issued_at, keep_detail, reads_rows, record_policy, recording, records};
use crate::decision::definition::{from_rows, hash_json};
use crate::decision::payload::{DecisionRunPayload, Mode, RequestBudgets, RunEnvironment};

const PROD: RunEnvironment = RunEnvironment::Production;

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

fn spec(flagged: bool) -> DecisionSpec {
    let flag = if flagged {
        "record_forecasts: true\n"
    } else {
        ""
    };
    parse(&format!("{flag}{SPEC}")).expect("the fixture parses")
}

/// `entities.key` (`sku`) qualified against the `skus` topic's view, as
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

fn payload(mode: Mode, keep: bool) -> DecisionRunPayload {
    DecisionRunPayload {
        run_id: Uuid::from_u128(1),
        workspace_id: Uuid::from_u128(7),
        org_id: Uuid::from_u128(2),
        revision_id: Uuid::from_u128(3),
        decision_name: "restock".into(),
        mode,
        candidates: vec![],
        budgets: RequestBudgets::default(),
        environment: RunEnvironment::Production,
        keep_detail: keep,
        window: None,
        parameters: None,
        hold: Vec::new(),
        comparison: None,
        series: None,
        apps: vec![],
    }
}

#[test]
fn issued_at_is_the_newest_read() {
    let at = |h: u32, m: u32| Utc.with_ymd_and_hms(2026, 12, 21, h, m, 0).unwrap();
    let claimed = at(9, 0);
    let pinned = json!({
        "initialState": at(10, 0).to_rfc3339(),
        "currentParameters": at(10, 5).to_rfc3339(),
        "inputs.demand.queried_at": at(11, 0).to_rfc3339(),
    });
    assert_eq!(
        issued_at(&pinned, claimed),
        at(10, 5),
        "the newest loader read"
    );
    assert_eq!(
        issued_at(&json!({}), claimed),
        claimed,
        "no loaders: the claim"
    );
    assert_eq!(issued_at(&Value::Null, claimed), claimed);
}

#[test]
fn backtest_and_unflagged_runs_record_nothing() {
    let rows = vec![row(0, "A", 0, "outputs.units", q(10.0))];
    assert!(records(&spec(true), Mode::Evaluate, PROD));
    assert!(records(&spec(true), Mode::Optimize, PROD));
    assert!(
        !records(&spec(true), Mode::Backtest, PROD),
        "a backtest is hindsight"
    );
    assert!(!records(&spec(false), Mode::Evaluate, PROD));
    assert!(
        recording(
            &spec(true),
            &payload(Mode::Backtest, false),
            Some(&rows),
            MEMBER.into()
        )
        .is_none()
    );
    assert!(
        recording(
            &spec(false),
            &payload(Mode::Optimize, false),
            Some(&rows),
            MEMBER.into()
        )
        .is_none()
    );
    let kept = recording(
        &spec(true),
        &payload(Mode::Evaluate, false),
        Some(&rows),
        MEMBER.into(),
    )
    .expect("records");
    assert_eq!(kept.rows, rows);
    assert_eq!(kept.entity_member, MEMBER);
    // Recording forces the detail, so the caps count it; nothing else changes.
    assert!(keep_detail(
        &payload(Mode::Evaluate, false),
        &spec(true),
        false
    ));
    assert!(!keep_detail(
        &payload(Mode::Evaluate, false),
        &spec(false),
        false
    ));
    assert!(!keep_detail(
        &payload(Mode::Backtest, false),
        &spec(true),
        false
    ));
    assert!(keep_detail(
        &payload(Mode::Backtest, false),
        &spec(true),
        true
    ));
    // The backtest's report reads the raw detail, so its rows are for a run that asked.
    assert!(!reads_rows(&payload(Mode::Backtest, false), &spec(true)));
    assert!(reads_rows(&payload(Mode::Backtest, true), &spec(true)));
    assert!(reads_rows(&payload(Mode::Evaluate, false), &spec(true)));
}

/// A7: `spec_hash` hashes the file as compiled, so one without the key hashes exactly as
/// before (no key ignored: `hash_json` of the row), and the key is read, not ignored.
#[test]
fn an_unflagged_spec_hashes_as_before() {
    let file = |flag: Option<bool>| {
        let mut def = json!({
            "name": "restock",
            "module": "restock.decision.ts",
            "entities": { "topic": "skus", "key": "sku" },
            "horizon": { "step": "day", "length": 3 },
            "scenarios": 4,
            "seed": 7,
            "inputs": { "demand": { "source": "custom" } },
            "state": { "x": "number" },
            "policies": [{ "export": "restockPolicy" }],
            "parameters": { "ship_qty": { "type": "int", "min": 0, "max": 8, "default": 0 } },
            "outputs": ["units", "cost"],
            "metrics": { "lost": { "sum": "cost" } },
            "goal": { "minimize": "p50(lost)" },
        });
        if let Some(on) = flag {
            def["record_forecasts"] = json!(on);
        }
        def
    };
    let unflagged = file(None);
    let read = from_rows(Uuid::nil(), "restock", &unflagged, None).unwrap();
    assert!(read.ignored_keys.is_empty());
    assert!(!read.spec.record_forecasts);
    assert_eq!(
        read.spec_hash,
        hash_json(&unflagged),
        "the hash is the row's, as before"
    );

    let flagged = file(Some(true));
    let read = from_rows(Uuid::nil(), "restock", &flagged, None).unwrap();
    assert!(read.ignored_keys.is_empty(), "this binary knows the key");
    assert!(read.spec.record_forecasts);
    assert_eq!(read.spec_hash, hash_json(&flagged));
    assert_ne!(
        read.spec_hash,
        hash_json(&unflagged),
        "a flagged file is another spec"
    );
}

#[test]
fn the_record_policy_matches_the_wire_constants() {
    let policy = record_policy();
    let retry = policy.retry.expect("a record command retries");
    assert_eq!(retry.max_retries, RECORD_MAX_RETRIES);
    assert_eq!(retry.retry_on, vec![RECORD_RETRYABLE.to_string()]);
    assert!(matches!(
        retry.backoff,
        agentic_core::delegation::BackoffStrategy::Exponential {
            initial_delay_ms: RECORD_BACKOFF_INITIAL_MS,
            max_delay_ms: RECORD_BACKOFF_MAX_MS,
        }
    ));
    assert!(policy.fallback_targets.is_empty());
}

const SYDNEY: &str = r#"
name: store
module: ./store.world.ts
stages:
  - name: daily
    grain: { entity: exp_sku_days.sku, time: sales.day, step: day, timezone: Australia/Sydney }
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
producers:
  - name: decision_restock
    source: push
    targets: [units]
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"#;

/// The ruling on A4 for decisions: `timezone: None`, so a world in another zone than UTC
/// takes the rows, each placed `k` steps after the world's day holding `issued_at`.
#[test]
fn a_decision_command_routes_into_a_sydney_world() {
    let world = parse_world(SYDNEY).expect("the world parses");
    let rows = vec![
        row(0, "A", 0, "outputs.units", q(10.0)),
        row(0, "A", 2, "outputs.units", q(12.0)),
    ];
    let cmds = commands(&facts(), &spec(true), MEMBER, &rows);
    let routed = route_command(&world, &cmds[0]);
    assert!(routed.skipped.is_empty(), "{:?}", routed.skipped);
    assert_eq!(routed.rows.t.len(), 2);
    assert_eq!(
        routed.rows.t[1] - routed.rows.t[0],
        2,
        "k counts world steps"
    );
}

/// A staging run records nothing: a staging host routes every side effect somewhere safe.
#[test]
fn a_staging_run_records_nothing() {
    let rows = vec![row(0, "A", 0, "outputs.units", q(10.0))];
    let staging = DecisionRunPayload {
        environment: RunEnvironment::Staging,
        ..payload(Mode::Evaluate, false)
    };
    assert!(!records(
        &spec(true),
        Mode::Evaluate,
        RunEnvironment::Staging
    ));
    assert!(!records(
        &spec(true),
        Mode::Optimize,
        RunEnvironment::Staging
    ));
    assert!(recording(&spec(true), &staging, Some(&rows), MEMBER.into()).is_none());
    assert!(
        !keep_detail(&staging, &spec(true), false),
        "no record, no forced detail"
    );
}
