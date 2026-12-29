//! What a backtest's engine hands back: the raw detail its report reads, and the detail rows
//! (the summary across scenarios) only when the run asked for them. A backtest has one
//! scenario, so the rows are one per detail value: 2.4 GB at the detail cap.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use oxy_decision::{Candidate, EvaluateResult, FixedPaths, summarize_detail};
use serde_json::json;
use uuid::Uuid;

use super::super::caps::Caps;
use super::super::codec::CurrentParameters;
use super::super::engine::{EngineArgs, EngineEnd, run_engine};
use super::super::hooks::{DbHooks, Fault};
use super::super::inputs::BuiltSource;
use super::super::payload::Mode;
use super::super::store::Claimant;
use super::adapter::restock;
use super::{no_json, session, spec};

const ENTITIES: [&str; 2] = ["A", "B"];

/// Hooks for a run that keeps detail: it saves and loads no batch, so they reach no database.
fn hooks(handle: tokio::runtime::Handle) -> DbHooks {
    DbHooks {
        db: sea_orm::DatabaseConnection::default(),
        who: Claimant::no_claim(Uuid::nil()),
        superseded: Arc::default(),
        handle,
        cancel: Default::default(),
        deadline: Instant::now() + Duration::from_secs(600),
        batches_done: 0,
        batches_planned: None,
        loaded: 0,
        saves: 0,
        level_bytes: None,
        fault: Fault::default(),
        engine_started: Arc::default(),
    }
}

/// `restock` replayed as a backtest: one scenario, the live parameters and one candidate.
fn backtest(asked: bool) -> EvaluateResult {
    let mut spec = spec();
    spec.history = None;
    spec.scenarios = 1;
    let source = |input: &str, v: f64| {
        let paths = ENTITIES.map(|e| {
            let key = (input.to_string(), e.to_string());
            (key, vec![v; spec.horizon.length])
        });
        let fixed: BuiltSource = Box::new(FixedPaths(BTreeMap::from(paths)));
        (input.to_string(), fixed)
    };
    let args = EngineArgs {
        entities: ENTITIES.map(String::from).to_vec(),
        initial: json!({ "state": { "warehouse": [1000, 1000], "fba_stock": [40, 200] } }),
        current: CurrentParameters::default(),
        mode: Mode::Backtest,
        candidates: vec![Candidate::from([("ship_qty".to_string(), 150.0)])],
        keep_detail: asked,
        caps: Caps {
            max_cells: u64::MAX,
            wall_secs: 600,
            heap_mb: 64,
            max_rows_per_batch: 1000,
            max_detail_values: u64::MAX,
        },
        sources: BTreeMap::from([source("demand", 10.0), source("lead_days", 8.0)]),
        forecast: None,
        measures: None,
        external_coefficients: BTreeMap::new(),
        observed: Default::default(),
        spec: spec.clone(),
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (module, _) = session(Box::new(restock), no_json());
    let ran = run_engine(args, module.into_inner(), &mut hooks(rt.handle().clone()));
    match ran.unwrap_or_else(|e| panic!("the backtest runs: {e}")) {
        EngineEnd::Evaluated(r) => r,
        EngineEnd::Optimized(_) => panic!("a backtest evaluates"),
    }
}

#[test]
fn decision_backtest_builds_detail_rows_only_when_asked() {
    let (plain, asked) = (backtest(false), backtest(true));
    assert!(
        plain.detail_rows.is_none(),
        "{} detail rows nobody asked for",
        plain.detail_rows.map_or(0, |r| r.len())
    );
    assert_eq!(plain.detail.as_ref().map(Vec::len), Some(2), "the report's");

    // Asked for: the same rows as ever, and nothing else differs.
    let details = asked.detail.as_ref().unwrap();
    let mut spec = spec();
    spec.scenarios = 1;
    let entities = ENTITIES.map(String::from);
    let rows = summarize_detail(&spec, &entities, details, &spec.quantiles);
    assert!(!rows.is_empty());
    assert_eq!(asked.detail_rows.as_ref(), Some(&rows));
    let without_rows = EvaluateResult {
        detail_rows: None,
        ..asked
    };
    assert_eq!(plain, without_rows);
}
