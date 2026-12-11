//! The phase-2 gate (design §5): Radish kitchen staffing, written as a decision file against
//! its control schema, resolves, validates and runs. `RadishModule` mirrors
//! `radish/radish.decision.js` (and its `.ts`) export for export; the platform test runs
//! the JS itself in the isolate.

use std::collections::BTreeMap;

use oxy_decision::causal::CausalGraph;
use oxy_decision::file::{parse_control, parse_file, resolve};
use oxy_decision::frame::Frame;
use oxy_decision::inputs::{InputSource, ScenarioPaths};
use oxy_decision::module::{
    BusinessLogicBatch, BusinessLogicOut, InitialState, Module, ModuleError, PolicyBatch,
};
use oxy_decision::spec::{DecisionSpec, EdgeSource};
use oxy_decision::{Budgets, NoHooks, RunInput, evaluate, optimize};

const FILE: &str = include_str!("radish/radish.decision.yml");
const CONTROL: &str = include_str!("radish/radish.control.yml");

const BASE: [f64; 3] = [30.0, 45.0, 20.0];
const STORES: [&str; 3] = ["s1", "s2", "s3"];

/// `ordersAt` in the JS: a daily sine around the store's base, plus a little per scenario.
fn orders_at(scenario: u32, store: usize, hour: usize) -> f64 {
    let day = 2.0 * std::f64::consts::PI * (hour % 24) as f64 / 24.0;
    BASE[store % 3] * (1.0 + 0.5 * day.sin()) + f64::from(scenario % 5)
}

/// `noShowsAt` in the JS.
fn no_shows_at(scenario: u32, store: usize, hour: usize) -> f64 {
    if (hour + 3 * scenario as usize + store) % 11 == 0 {
        1.0
    } else {
        0.0
    }
}

fn spec() -> DecisionSpec {
    let file = parse_file(FILE).expect("radish.decision.yml parses");
    let control = parse_control(CONTROL).expect("radish.control.yml parses");
    resolve(&file, Some(&control)).expect("radish resolves against its control schema")
}

fn column(rows: usize, v: f64) -> Vec<f64> {
    vec![v; rows]
}

/// `initialState` in the JS, with `backlog` per store.
fn initial(backlog: [f64; 3]) -> InitialState {
    let n = STORES.len();
    let mut state = Frame::new(n);
    state.insert("staff_rostered", column(n, 3.0)).unwrap();
    state.insert("backlog", backlog.to_vec()).unwrap();
    let mut attributes = Frame::new(n);
    attributes.insert("order_value", column(n, 18.0)).unwrap();
    attributes.insert("hourly_wage", column(n, 22.0)).unwrap();
    attributes
        .insert("orders_per_staff_hour", column(n, 15.0))
        .unwrap();
    let last_day = |e: usize| (0..24).map(|h| orders_at(0, e, h)).collect::<Vec<_>>();
    let per_store: Vec<Vec<f64>> = (0..n).map(last_day).collect();
    InitialState {
        state,
        attributes,
        history: BTreeMap::from([
            ("served".to_string(), per_store.clone()),
            ("orders_observed".to_string(), per_store),
        ]),
        forecast: None,
    }
}

/// `sampler` in the JS, as the engine's fixed per-scenario paths: as many scenarios as an
/// optimize draws (it re-scores its top on fresh ones).
fn paths(spec: &DecisionSpec) -> ScenarioPaths {
    let steps = spec.horizon.length;
    let mut out = BTreeMap::new();
    for s in 0..oxy_decision::scenarios_drawn(spec, true) {
        for (e, store) in STORES.iter().enumerate() {
            let orders = (0..steps).map(|t| orders_at(s, e, t)).collect();
            let no_shows = (0..steps).map(|t| no_shows_at(s, e, t)).collect();
            out.insert(("orders".into(), store.to_string(), s), orders);
            out.insert(("no_shows".into(), store.to_string(), s), no_shows);
        }
    }
    ScenarioPaths(out)
}

fn missing(export: &str, t: usize, what: &str) -> ModuleError {
    ModuleError {
        export: export.into(),
        t,
        why: format!("missing column {what}"),
        row: None,
    }
}

/// `staffingPolicy` and `businessLogic` from the JS.
struct RadishModule;

impl Module for RadishModule {
    fn policy(&mut self, export: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let col = |name: &str| {
            b.parameters
                .get(name)
                .ok_or_else(|| missing(export, b.t, name))
        };
        let (per_hundred, min_staff) = (col("staff_per_100_orders")?, col("min_staff")?);
        let window = (b.history.series.get("orders_observed"))
            .ok_or_else(|| missing(export, b.t, "history.orders_observed"))?;
        let len = b.history.length;
        let rows = b.shape.rows();
        let staff = (0..rows)
            .map(|r| {
                let real = b.history.known[r] as usize;
                let peak = (len - real..len)
                    .map(|k| window[r * len + k])
                    .fold(0.0, f64::max);
                min_staff[r].max((per_hundred[r] * peak / 100.0).ceil())
            })
            .collect();
        let mut out = Frame::new(rows);
        out.insert("staff", staff).unwrap();
        Ok(out)
    }

    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        let get = |f: &Frame, name: &str| {
            f.get(name)
                .map(<[f64]>::to_vec)
                .ok_or_else(|| missing(export, b.t, name))
        };
        let (backlog, staff) = (get(b.state, "backlog")?, get(b.actions, "staff")?);
        let (orders, no_shows) = (get(b.inputs, "orders")?, get(b.inputs, "no_shows")?);
        let per_staff = get(b.attributes, "orders_per_staff_hour")?;
        let n = b.shape.rows();
        let mut cols: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        for r in 0..n {
            let on_shift = (staff[r] - no_shows[r]).max(0.0);
            let capacity = on_shift * per_staff[r];
            let demand = orders[r] + backlog[r];
            let served = demand.min(capacity);
            let left = demand - served;
            let wait = if left > 0.0 {
                left / capacity.max(1.0) * 60.0
            } else {
                0.0
            };
            for (name, v) in [
                ("staff_rostered", staff[r]),
                ("backlog", left),
                ("served", served),
                ("orders_observed", orders[r]),
                ("wait_minutes", wait),
                ("labor_hours", on_shift),
                ("unserved", left),
            ] {
                cols.entry(name).or_default().push(v);
            }
        }
        let mut state = Frame::new(n);
        let mut outputs = Frame::new(n);
        for (name, col) in cols {
            let into = match name {
                "staff_rostered" | "backlog" => &mut state,
                _ => &mut outputs,
            };
            into.insert(name, col).unwrap();
        }
        Ok(BusinessLogicOut {
            state,
            outputs,
            schedule: BTreeMap::new(),
        })
    }
}

fn input<'a>(
    spec: &'a DecisionSpec,
    module: &'a mut RadishModule,
    backlog: [f64; 3],
) -> RunInput<'a> {
    RunInput {
        rows: None,
        spec,
        entities: STORES.iter().map(|s| s.to_string()).collect(),
        initial: initial(backlog),
        inputs: BTreeMap::from([
            (
                "orders".to_string(),
                Box::new(paths(spec)) as Box<dyn InputSource>,
            ),
            ("no_shows".to_string(), Box::new(paths(spec))),
        ]),
        module,
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets::default(),
        hooks: Box::leak(Box::new(NoHooks)),
    }
}

#[test]
fn radish_file_resolves_and_validates() {
    let spec = spec();
    assert_eq!(spec.name, "radish_staffing");
    assert_eq!(spec.horizon.length, 168);
    assert_eq!(
        spec.parameters.keys().collect::<Vec<_>>(),
        ["min_staff", "staff_per_100_orders"]
    );
    // One narrowing, inside the schema's [1, 10]; the schema's bounds stay the live check.
    assert_eq!(
        spec.live_bounds.get("staff_per_100_orders"),
        Some(&(1.0, 10.0))
    );
    assert!(spec.held.is_empty(), "both are searched");
    let (name, edge) = &spec.causal[0];
    assert_eq!(name, "long_wait_lost");
    assert_eq!(edge.driver.as_deref(), Some("outputs.wait_minutes"));
    assert!(
        spec.business_logic.is_none(),
        "coded `businessLogic` export"
    );
}

#[test]
fn radish_optimizes_on_stub_data() {
    let spec = spec();
    let mut m = RadishModule;
    let out = optimize(input(&spec, &mut m, [0.0; 3]), false).expect("radish optimizes");
    assert!(out.partial.is_none());
    assert!(
        !out.top.is_empty(),
        "a feasible staffing: {:?}",
        out.infeasible
    );
    assert!(
        out.edges_used
            .contains(&("long_wait_lost".to_string(), EdgeSource::Assumed))
    );
    assert!(out.top[0].metrics.contains_key("profit"));
}

/// Review fix C, ruling R28: store `s3` starts with 2 000 orders waiting, so its first
/// hour's wait is far past 100 minutes, where `1 + c · ln(1 + wait/10) / ln 2` is below 0
/// for most coefficients the edge samples. The factor floors at 0: the next hour's orders
/// are exactly 0 there, never negative, and the run counts every floored row-step.
#[test]
fn radish_long_backlog_floors_orders_at_zero() {
    let spec = spec();
    let mut m = RadishModule;
    let out =
        evaluate(input(&spec, &mut m, [0.0, 0.0, 2000.0]), &[], true).expect("radish evaluates");
    let detail = &out.detail.as_ref().unwrap()[0];
    let lowest = (detail.steps.iter())
        .flat_map(|s| s.inputs.get("orders").unwrap().iter().copied())
        .fold(f64::INFINITY, f64::min);
    assert!(lowest >= 0.0, "orders went to {lowest}");

    let graph = CausalGraph::compile(&spec, &BTreeMap::new(), &BTreeMap::new()).unwrap();
    let scenarios: Vec<u32> = (0..spec.scenarios).collect();
    let coef = &graph.sample(spec.seed, &scenarios)["long_wait_lost"];
    let entities = STORES.len();
    let mut floored = 0;
    let mut most_negative = 0.0f64;
    for (s, &c) in scenarios.iter().zip(coef) {
        let row = *s as usize * entities + 2;
        let wait = detail.steps[0].outputs.get("wait_minutes").unwrap()[row];
        assert!(wait >= 100.0, "scenario {s}: wait {wait}");
        let factor = 1.0 + c * (wait / 10.0).ln_1p() / std::f64::consts::LN_2;
        let base = orders_at(*s, 2, 1);
        let orders = detail.steps[1].inputs.get("orders").unwrap()[row];
        if factor < 0.0 {
            floored += 1;
            most_negative = most_negative.min(factor * base);
            assert_eq!(orders, 0.0, "scenario {s}: c {c}, wait {wait}");
        } else {
            assert!((orders - factor * base).abs() < 1e-9, "scenario {s}");
        }
    }
    assert!(floored > 0, "some scenario's factor went below 0");
    let hits = out.causal_floor_hits.get("long_wait_lost").copied();
    assert!(hits >= Some(floored as u64), "{:?}", out.causal_floor_hits);
    eprintln!(
        "radish floor: {floored}/{} scenarios floored at hour 1 (unfloored orders down to \
         {most_negative:.2}); causal_floor_hits = {:?}",
        spec.scenarios, out.causal_floor_hits
    );
}
