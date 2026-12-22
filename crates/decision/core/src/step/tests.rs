use std::collections::BTreeMap;

use super::*;
use crate::business_logic::BusinessLogicScope;
use crate::module::{BusinessLogicBatch, BusinessLogicOut, ModuleError, PolicyBatch};
use crate::spec;

mod cost;

/// One `int` state field, one input, one output with a 7-step history, one policy `p`.
fn spec_with(lines: &[&str], steps: usize) -> DecisionSpec {
    spec_ext(lines, steps, "parameters: {}")
}

/// `spec_with`, with `extra` (the `parameters:` block and anything after it) in place.
/// Declared logic must read every delay line, so `pipe` (scheduled by the coded logic)
/// is read into a local the statements ignore.
fn spec_ext(lines: &[&str], steps: usize, extra: &str) -> DecisionSpec {
    let read_pipe = ["arrived = pipe.arrive()"];
    let bl: String = (read_pipe.iter().chain(lines))
        .map(|l| format!("\n  - \"{l}\""))
        .collect();
    spec::parse(&format!(
        r#"
name: unit
module: functions/unit.decision.ts
entities: {{ topic: t, key: k }}
horizon: {{ step: day, length: {steps} }}
scenarios: 1
seed: 1
inputs: {{ d: {{ source: custom }} }}
state: {{ level: int, pipe: delay }}
history: {{ length: 7, series: [unmet] }}
policies: [{{ export: p }}]
{extra}
outputs: [unmet]
business_logic:{bl}
metrics: {{ m: {{ sum: "unmet" }} }}
goal: {{ maximize: "p50(m)" }}
"#
    ))
    .unwrap()
}

/// Returns `actions` from `p` and records every history it is shown; its coded business
/// logic schedules `lag` on `pipe`.
struct Scripted {
    actions: Frame,
    seen: Vec<History>,
    lag: f64,
}

impl Module for Scripted {
    fn policy(&mut self, _: &str, batch: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        self.seen.push(batch.history.clone());
        Ok(self.actions.clone())
    }

    fn business_logic(
        &mut self,
        _: &str,
        batch: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        let rows = batch.state.len();
        let mut state = Frame::new(rows);
        state.insert("level", vec![0.0; rows]).unwrap();
        let mut outputs = Frame::new(rows);
        outputs.insert("unmet", vec![0.0; rows]).unwrap();
        Ok(BusinessLogicOut {
            state,
            outputs,
            schedule: BTreeMap::from([("pipe".into(), (vec![1.0; rows], vec![self.lag; rows]))]),
        })
    }
}

fn scripted(actions: Frame) -> Scripted {
    Scripted {
        actions,
        seen: vec![],
        lag: 1.0,
    }
}

fn run(
    spec: &DecisionSpec,
    entities: &[&str],
    module: &mut dyn Module,
    history: BTreeMap<String, Vec<Vec<f64>>>,
) -> Result<BatchOutcome, DecisionError> {
    run_with(spec, entities, module, history, false)
}

fn run_with(
    spec: &DecisionSpec,
    entities: &[&str],
    module: &mut dyn Module,
    history: BTreeMap<String, Vec<Vec<f64>>>,
    coded: bool,
) -> Result<BatchOutcome, DecisionError> {
    let setup = Setup {
        history,
        coded,
        ..Setup::new(entities.len())
    };
    run_setup(spec, entities, module, setup)
}

/// What a unit run varies: the scenario id, per-entity `level`, per-row parameters.
struct Setup {
    scenario: u32,
    level: Vec<f64>,
    parameters: Vec<(&'static str, Vec<f64>)>,
    history: BTreeMap<String, Vec<Vec<f64>>>,
    coded: bool,
}

impl Setup {
    fn new(entities: usize) -> Self {
        Self {
            scenario: 0,
            level: vec![0.0; entities],
            parameters: vec![],
            history: BTreeMap::new(),
            coded: false,
        }
    }
}

fn declared_logic(spec: &DecisionSpec) -> DeclaredBusinessLogic {
    let names = |m: Vec<&str>| m.into_iter().map(String::from).collect::<Vec<_>>();
    let scope = BusinessLogicScope {
        state: &spec.state,
        inputs: &names(spec.inputs.keys().map(String::as_str).collect()),
        outputs: &spec.outputs,
        attributes: &[],
        parameters: &names(spec.parameters.keys().map(String::as_str).collect()),
        causal: &names(spec.causal.iter().map(|(n, _)| n.as_str()).collect()),
    };
    DeclaredBusinessLogic::compile(spec.business_logic.as_ref().unwrap(), &scope).unwrap()
}

fn initial_state(
    entities: usize,
    level: Vec<f64>,
    history: BTreeMap<String, Vec<Vec<f64>>>,
) -> InitialState {
    let mut state = Frame::new(entities);
    state.insert("level", level).unwrap();
    InitialState {
        state,
        attributes: Frame::new(entities),
        history,
        forecast: None,
    }
}

fn run_setup(
    spec: &DecisionSpec,
    entities: &[&str],
    module: &mut dyn Module,
    setup: Setup,
) -> Result<BatchOutcome, DecisionError> {
    let e = entities.len();
    let steps = spec.horizon.length;
    let names = |m: Vec<&str>| m.into_iter().map(String::from).collect::<Vec<_>>();
    let bl = declared_logic(spec);
    let causal = CausalGraph::compile(spec, &BTreeMap::new(), &BTreeMap::new()).unwrap();
    let metrics = CompiledMetrics::none();
    let plan = StepPlan {
        rows: None,
        spec,
        business_logic: match setup.coded {
            true => BusinessLogicImpl::Coded("businessLogic"),
            false => BusinessLogicImpl::Declared(&bl),
        },
        causal: &causal,
        metrics: &metrics,
    };
    let initial = initial_state(e, setup.level, setup.history);
    let base = BTreeMap::from([("d".to_string(), vec![vec![1.0; steps]; e])]);
    let shape = BatchShape {
        candidates: 1,
        scenarios: 1,
        entities: e,
    };
    let mut parameters = Frame::new(shape.rows());
    for (name, col) in setup.parameters {
        parameters.insert(name, col).unwrap();
    }
    let scenarios = vec![setup.scenario];
    let coef = causal.sample(spec.seed, &scenarios);
    let batch = BatchRun {
        shape,
        parameters,
        scenarios,
        per_entity_totals: false,
    };
    let entities = names(entities.to_vec());
    let input = BatchInput {
        initial: &initial,
        entities: &entities,
        base_inputs: &base,
        coefficients: &coef,
        batch: &batch,
        keep_detail: true,
    };
    run_batch(&plan, module, &input)
}

#[test]
fn short_history_is_padded_and_counted() {
    let spec = spec_with(&["unmet = 9"], 2);
    let mut m = scripted(Frame::new(1));
    let history = BTreeMap::from([("unmet".to_string(), vec![vec![1.0, 2.0, 3.0]])]);
    run(&spec, &["A"], &mut m, history).unwrap();
    assert_eq!(m.seen[0].length, 7);
    assert_eq!(m.seen[0].series["unmet"], [0., 0., 0., 0., 1., 2., 3.]);
    assert_eq!(m.seen[0].known, [3]);
    // The step's output joins the window; the padding shrinks by one.
    assert_eq!(m.seen[1].series["unmet"], [0., 0., 0., 1., 2., 3., 9.]);
    assert_eq!(m.seen[1].known, [4]);
}

#[test]
fn a_long_history_keeps_the_most_recent_values() {
    let spec = spec_with(&["unmet = 0"], 1);
    let mut m = scripted(Frame::new(1));
    let real: Vec<f64> = (1..=9).map(f64::from).collect();
    run(
        &spec,
        &["A"],
        &mut m,
        BTreeMap::from([("unmet".into(), vec![real])]),
    )
    .unwrap();
    assert_eq!(m.seen[0].series["unmet"], [3., 4., 5., 6., 7., 8., 9.]);
    assert_eq!(m.seen[0].known, [7]);
}

#[test]
fn a_short_policy_column_names_export_field_and_step() {
    let spec = spec_with(&["unmet = 0"], 1);
    let mut short = Frame::new(1);
    short.insert("fbm_listed", vec![1.0]).unwrap();
    let err = run(&spec, &["A", "B"], &mut scripted(short), BTreeMap::new()).unwrap_err();
    let DecisionError::Module(e) = err else {
        panic!("expected a module error, got {err}");
    };
    assert_eq!((e.export.as_str(), e.t), ("p", 0));
    assert!(e.why.contains("fbm_listed"), "{}", e.why);
}

#[test]
fn a_missing_action_field_is_refused() {
    let spec = spec_with(&["unmet = action.ship"], 1);
    let err = run(&spec, &["A"], &mut scripted(Frame::new(1)), BTreeMap::new()).unwrap_err();
    assert!(err.to_string().contains("`ship`"), "{err}");
    assert!(err.to_string().contains("`p`"), "{err}");
}

#[test]
fn a_non_finite_output_names_where() {
    let spec = spec_with(&["unmet = 1 / 0"], 1);
    let err = run(&spec, &["A"], &mut scripted(Frame::new(1)), BTreeMap::new()).unwrap_err();
    match err {
        DecisionError::NonFinite {
            field,
            entity,
            scenario,
            candidate,
            t,
        } => assert_eq!(
            (field.as_str(), entity.as_str(), scenario, candidate, t),
            ("unmet", "A", 0, 0, 0)
        ),
        other => panic!("expected NonFinite, got {other}"),
    }
}

#[test]
fn a_fractional_int_state_is_refused() {
    let spec = spec_with(&["level = 63.75;  unmet = 0"], 1);
    let err = run(&spec, &["A"], &mut scripted(Frame::new(1)), BTreeMap::new()).unwrap_err();
    match err {
        DecisionError::NotIntegral { field, value, .. } => {
            assert_eq!((field.as_str(), value), ("level", 63.75));
        }
        other => panic!("expected NotIntegral, got {other}"),
    }
}

#[test]
fn a_coded_schedule_that_rounds_below_one_step_is_refused() {
    let spec = spec_with(&["unmet = 0"], 1);
    for (lag, why) in [(0.4, "at least 1"), (f64::NAN, "not a finite")] {
        let mut m = scripted(Frame::new(1));
        m.lag = lag;
        let err = run_with(&spec, &["A"], &mut m, BTreeMap::new(), true).unwrap_err();
        let DecisionError::Schedule {
            by,
            line,
            entity,
            t,
            why: text,
            ..
        } = err
        else {
            panic!("expected a schedule refusal, got {err}");
        };
        assert_eq!(
            (by.as_str(), line.as_str(), entity.as_str(), t),
            ("businessLogic", "pipe", "A", 0)
        );
        assert!(text.contains(why), "{text}");
    }
}

#[test]
fn a_coded_schedule_arrives_and_shows_in_flight() {
    let spec = spec_with(&["unmet = 0"], 3);
    let mut m = scripted(Frame::new(1));
    m.lag = 2.0;
    let d = run_with(&spec, &["A"], &mut m, BTreeMap::new(), true)
        .unwrap()
        .detail
        .unwrap();
    let pipe: Vec<f64> = d
        .steps
        .iter()
        .map(|s| s.state_before.get("pipe").unwrap()[0])
        .collect();
    // One unit per step, two steps in flight: 0, 1, then 2 (step 0's arrives at step 2,
    // after the policies saw it).
    assert_eq!(pipe, [0., 1., 2.]);
    assert_eq!(d.steps[2].state_after.get("pipe").unwrap(), [2.]);
}

/// Field, entity, scenario, candidate, step of a `NonFinite` refusal.
fn non_finite(r: Result<BatchOutcome, DecisionError>) -> (String, String, u32, usize, usize) {
    match r {
        Err(DecisionError::NonFinite {
            field,
            entity,
            scenario,
            candidate,
            t,
        }) => (field, entity, scenario, candidate, t),
        Err(other) => panic!("expected NonFinite, got {other}"),
        Ok(_) => panic!("expected NonFinite, the run succeeded"),
    }
}

fn at(field: &str, entity: &str) -> (String, String, u32, usize, usize) {
    (field.into(), entity.into(), 7, 0, 0)
}

#[test]
fn a_nan_action_is_refused_even_when_a_comparison_would_absorb_it() {
    let spec = spec_with(&["unmet = if(action.x > 0, 1, 0)"], 1);
    let mut actions = Frame::new(2);
    actions.insert("x", vec![1.0, f64::NAN]).unwrap();
    let setup = Setup {
        scenario: 7,
        ..Setup::new(2)
    };
    let r = run_setup(&spec, &["A", "B"], &mut scripted(actions), setup);
    assert_eq!(non_finite(r), at("x", "B"));
}

#[test]
fn a_nan_initial_state_is_refused() {
    // The business logic overwrites `level`, so only a check at the start can see it.
    let spec = spec_with(&["level = 0;  unmet = 0"], 1);
    let setup = Setup {
        scenario: 7,
        level: vec![0.0, f64::NAN],
        ..Setup::new(2)
    };
    let r = run_setup(&spec, &["A", "B"], &mut scripted(Frame::new(2)), setup);
    assert_eq!(non_finite(r), at("level", "B"));
}

#[test]
fn a_fractional_int_initial_state_is_refused() {
    let spec = spec_with(&["level = 0;  unmet = 0"], 1);
    let setup = Setup {
        scenario: 7,
        level: vec![0.0, 2.5],
        ..Setup::new(2)
    };
    match run_setup(&spec, &["A", "B"], &mut scripted(Frame::new(2)), setup) {
        Err(DecisionError::NotIntegral {
            field,
            entity,
            scenario,
            t,
            value,
            ..
        }) => assert_eq!(
            (field.as_str(), entity.as_str(), scenario, t, value),
            ("level", "B", 7, 0, 2.5)
        ),
        Err(other) => panic!("expected NotIntegral, got {other}"),
        Ok(_) => panic!("expected NotIntegral, the run succeeded"),
    }
}

#[test]
fn an_infinite_adjusted_input_is_refused() {
    // Finite base path, finite coefficient and parameter: 1 * (1 + 1e308 * 10) = inf.
    let spec = spec_ext(
        &["unmet = min(d, 0)"],
        1,
        "parameters: { g: { type: number, min: 0, max: 10, default: 0 } }\n\
         causal: { boost: { action: g, affects: d, source: assumed, coefficient: 1e308 } }",
    );
    let setup = Setup {
        scenario: 7,
        parameters: vec![("g", vec![0.0, 10.0])],
        ..Setup::new(2)
    };
    let r = run_setup(&spec, &["A", "B"], &mut scripted(Frame::new(2)), setup);
    assert_eq!(non_finite(r), at("d", "B"));
}
