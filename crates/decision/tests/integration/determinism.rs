//! Same inputs, same answer: a three-entity stocking model whose demand paths are drawn
//! from `input_stream` noise, run through `optimize` and `evaluate`.

use std::collections::BTreeMap;

use oxy_decision::module::{BusinessLogicBatch, BusinessLogicOut};
use oxy_decision::seed::input_stream;
use oxy_decision::{
    Budgets, Candidate, DecisionError, DecisionSpec, Detail, Frame, InitialState, InputError,
    InputSource, Module, ModuleError, NoHooks, Override, PolicyBatch, Rng, RunInput, ScenarioPaths,
    evaluate, optimize, parse,
};

const STOCKING: &str = r#"
name: stocking
module: functions/stocking.decision.ts
entities: { topic: skus, key: sku }
horizon: { step: day, length: 10 }
scenarios: 30
seed: 2026
inputs:
  demand: { source: custom }
state:
  stock: number
  pipeline: delay
policies:
  - export: orderPolicy
parameters:
  cover_min: { type: int, min: 1, max: 7, default: 3 }
  order_qty: { type: number, min: 0, max: 50, step: 10, default: 20 }
outputs: [sold, unmet]
business_logic:
  - "pipeline.schedule(order, after: 2)"
  - "stock += pipeline.arrive()"
  - "sold = min(demand, stock);  stock -= sold"
  - "unmet = demand - sold"
metrics:
  units: { sum: "sold" }
  lost: { sum: "unmet" }
goal:
  maximize: "p50(units)"
constraints:
  - "p95(lost) <= 400"
search: { budget: 12, method: halving, top_k: 3 }
"#;

const ALL: [&str; 3] = ["A", "B", "C"];

/// Orders `order_qty` when stock plus pipeline is under `cover_min × 10`; echoes the
/// `cover_min` it saw as action `cover_seen`. Counts its calls.
#[derive(Default)]
struct Stocking {
    calls: usize,
}

fn col<'f>(f: &'f Frame, name: &str, t: usize) -> Result<&'f [f64], ModuleError> {
    f.get(name).ok_or_else(|| ModuleError {
        export: "orderPolicy".into(),
        t,
        why: format!("no column `{name}`"),
        row: None,
    })
}

impl Module for Stocking {
    fn policy(&mut self, _export: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        self.calls += 1;
        let (stock, pipe) = (col(b.state, "stock", b.t)?, col(b.state, "pipeline", b.t)?);
        let (cover, qty) = (
            col(b.parameters, "cover_min", b.t)?,
            col(b.parameters, "order_qty", b.t)?,
        );
        let order = (0..stock.len())
            .map(|r| match stock[r] + pipe[r] < cover[r] * 10.0 {
                true => qty[r],
                false => 0.0,
            })
            .collect();
        let mut f = Frame::new(stock.len());
        f.insert("order", order).unwrap();
        f.insert("cover_seen", cover.to_vec()).unwrap();
        Ok(f)
    }

    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        Err(ModuleError {
            export: export.into(),
            t: b.t,
            why: "declared business logic only".into(),
            row: None,
        })
    }
}

fn spec() -> DecisionSpec {
    parse(STOCKING).unwrap()
}

/// Demand per entity and scenario from the entity's own `input_stream`, for all three, for
/// every scenario an optimize draws.
fn demand(spec: &DecisionSpec) -> Box<dyn InputSource> {
    let mut paths = BTreeMap::new();
    for e in ALL {
        for s in 0..oxy_decision::scenarios_drawn(spec, true) {
            let mut rng = input_stream(spec.seed, "demand", e, s);
            let path = (0..spec.horizon.length)
                .map(|_| (5.0 + 10.0 * rng.uniform()).round())
                .collect();
            paths.insert(("demand".to_string(), e.to_string(), s), path);
        }
    }
    Box::new(ScenarioPaths(paths))
}

/// Demand drawn from the stream the engine hands the source: `input_stream(seed, input,
/// entity key, scenario)`, so this exercises the per-key streams through `materialize`.
struct Noise;

impl InputSource for Noise {
    fn path(
        &self,
        _: &str,
        _: &str,
        _: u32,
        rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        Ok((0..steps)
            .map(|_| (5.0 + 10.0 * rng.uniform()).round())
            .collect())
    }
}

fn input<'a>(
    spec: &'a DecisionSpec,
    module: &'a mut Stocking,
    entities: &[&str],
    current: Option<Candidate>,
    overrides: Vec<Override>,
) -> RunInput<'a> {
    let mut state = Frame::new(entities.len());
    state.insert("stock", vec![30.0; entities.len()]).unwrap();
    RunInput {
        rows: None,
        spec,
        entities: entities.iter().map(|e| e.to_string()).collect(),
        initial: InitialState {
            state,
            attributes: Frame::new(entities.len()),
            history: BTreeMap::new(),
            forecast: None,
        },
        inputs: BTreeMap::from([("demand".to_string(), demand(spec))]),
        module,
        hooks: Box::leak(Box::new(NoHooks)),
        external_coefficients: BTreeMap::new(),
        current,
        overrides,
        entity_live: vec![],
        budgets: Budgets::default(),
    }
}

fn candidate(cover_min: f64, order_qty: f64) -> Candidate {
    Candidate::from([
        ("cover_min".to_string(), cover_min),
        ("order_qty".to_string(), order_qty),
    ])
}

/// `name` on one row of a step's frames (outputs, inputs, actions, state after).
fn at(d: &Detail, t: usize, name: &str, row: usize) -> f64 {
    let s = &d.steps[t];
    [&s.outputs, &s.inputs, &s.actions, &s.state_after]
        .into_iter()
        .find_map(|f| f.get(name))
        .unwrap_or_else(|| panic!("no column `{name}`"))[row]
}

#[test]
fn same_seed_same_optimize_result() -> Result<(), DecisionError> {
    let (spec_a, spec_b) = (spec(), spec());
    let (mut m_a, mut m_b) = (Stocking::default(), Stocking::default());
    let first = optimize(input(&spec_a, &mut m_a, &ALL, None, vec![]), false)?;
    let second = optimize(input(&spec_b, &mut m_b, &ALL, None, vec![]), false)?;
    assert_eq!(first, second);
    assert!(!first.top.is_empty() || !first.infeasible.is_empty());
    Ok(())
}

#[test]
fn adding_an_entity_leaves_the_others_paths_alone() -> Result<(), DecisionError> {
    let spec = spec();
    let (mut m2, mut m3) = (Stocking::default(), Stocking::default());
    let noisy = |entities, module| {
        let mut run = input(&spec, module, entities, None, vec![]);
        run.inputs.insert("demand".into(), Box::new(Noise));
        run
    };
    let two = evaluate(noisy(&ALL[..2], &mut m2), &[], true)?;
    let three = evaluate(noisy(&ALL, &mut m3), &[], true)?;
    let (two, three) = (&two.detail.unwrap()[0], &three.detail.unwrap()[0]);
    for s in 0..spec.scenarios as usize {
        for e in 0..2 {
            for t in 0..spec.horizon.length {
                for name in ["demand", "order", "sold", "unmet", "stock"] {
                    assert_eq!(
                        at(two, t, name, s * 2 + e),
                        at(three, t, name, s * 3 + e),
                        "{name}, entity {}, scenario {s}, step {t}",
                        ALL[e]
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn every_candidate_sees_the_same_scenarios() -> Result<(), DecisionError> {
    let spec = spec();
    let mut m = Stocking::default();
    let lean_and_rich = [candidate(1.0, 0.0), candidate(7.0, 50.0)];
    let out = evaluate(
        input(&spec, &mut m, &ALL, None, vec![]),
        &lean_and_rich,
        true,
    )?;
    let detail = out.detail.unwrap();
    assert_eq!(detail.len(), 3, "the baseline, then the two candidates");
    let (lean, rich) = (&detail[1], &detail[2]);
    let entities = ALL.len();
    for t in 0..spec.horizon.length {
        for e in 0..entities {
            let row = 3 * entities + e;
            assert_eq!(at(lean, t, "demand", row), at(rich, t, "demand", row));
        }
    }
    let units = |i: usize| out.candidates[i].metrics["units"].mean;
    assert_ne!(units(1), units(2), "the candidates themselves differ");
    Ok(())
}

#[test]
fn the_baseline_is_the_live_parameters() -> Result<(), DecisionError> {
    let spec = spec();
    for (current, want) in [
        (Some(candidate(5.0, 30.0)), candidate(5.0, 30.0)),
        (None, candidate(3.0, 20.0)),
        // A partial `currentParameters()` is completed from the spec defaults.
        (
            Some(Candidate::from([("cover_min".to_string(), 6.0)])),
            candidate(6.0, 20.0),
        ),
    ] {
        let mut m = Stocking::default();
        let out = optimize(input(&spec, &mut m, &ALL, current, vec![]), false)?;
        assert_eq!(out.baseline.candidate, want);
    }
    Ok(())
}

fn hold_b() -> Override {
    Override {
        entity: "B".into(),
        parameter: "cover_min".into(),
        value: 5.0,
    }
}

#[test]
fn an_override_holds_its_entity_in_every_candidate() -> Result<(), DecisionError> {
    let spec = spec();
    let mut m = Stocking::default();
    let two = &ALL[..2];
    let cands = [candidate(1.0, 20.0), candidate(3.0, 20.0)];
    let out = evaluate(
        input(&spec, &mut m, two, None, vec![hold_b()]),
        &cands,
        true,
    )?;
    let detail = out.detail.unwrap();
    // The baseline (cover_min 3) holds B at 5 too.
    for (i, want_a) in [(0, 3.0), (1, 1.0), (2, 3.0)] {
        for s in 0..spec.scenarios as usize {
            for t in 0..spec.horizon.length {
                assert_eq!(at(&detail[i], t, "cover_seen", s * 2), want_a);
                assert_eq!(at(&detail[i], t, "cover_seen", s * 2 + 1), 5.0);
            }
        }
    }
    let mut m = Stocking::default();
    let out = optimize(input(&spec, &mut m, two, None, vec![hold_b()]), false)?;
    assert_eq!(out.overridden, [hold_b()]);
    Ok(())
}

#[test]
fn an_unknown_override_is_refused() {
    let spec = spec();
    for (entity, parameter) in [("Z", "cover_min"), ("B", "nope")] {
        let o = Override {
            entity: entity.into(),
            parameter: parameter.into(),
            value: 1.0,
        };
        let mut m = Stocking::default();
        let err = optimize(input(&spec, &mut m, &ALL, None, vec![o]), false).unwrap_err();
        match err {
            DecisionError::UnknownOverride {
                entity: e,
                parameter: p,
            } => {
                assert_eq!((e.as_str(), p.as_str()), (entity, parameter));
            }
            other => panic!("expected UnknownOverride, got {other:?}"),
        }
        assert_eq!(m.calls, 0, "refused before the module is called");
    }
}
