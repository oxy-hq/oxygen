//! Design §4.4b: an action edge reads the action at `t − lag`, lag 0 being this step's
//! action after the policies. A policy-set action drives two multiply edges, lag 0 and
//! lag 1, under declared and coded business logic.

use std::collections::BTreeMap;

use oxy_decision::module::{BusinessLogicBatch, BusinessLogicOut};
use oxy_decision::{
    Budgets, DecisionError, DecisionSpec, FixedPaths, Frame, InitialState, InputSource, Module,
    ModuleError, NoHooks, PolicyBatch, RunInput, evaluate, parse,
};

const PUSHES: &str = r#"
name: pushes
module: functions/pushes.decision.ts
entities: { topic: t, key: k }
horizon: { step: day, length: 4 }
scenarios: 1
seed: 5
inputs:
  d0: { source: custom }
  d1: { source: custom }
state: {}
policies: [{ export: pushPolicy }]
parameters:
  knob: { type: int, min: 0, max: 0, default: 0 }
causal:
  now: { action: push, affects: d0, form: multiply, lag: 0, source: assumed, coefficient: 0.5 }
  before: { action: push, affects: d1, form: multiply, lag: 1, source: assumed, coefficient: 0.5 }
outputs: [x]
business_logic:
  - "x = d0 + d1"
metrics:
  m: { sum: "x" }
  pushed: { sum: "action.push" }
goal: { maximize: "p50(m)" }
"#;

/// `push = t` on every row; coded `businessLogic` is `x = d0 + d1`, as declared. Neither
/// reads `push`: only the edges do.
struct Pushes;

fn get<'f>(f: &'f Frame, name: &str, export: &str, t: usize) -> Result<&'f [f64], ModuleError> {
    f.get(name).ok_or_else(|| ModuleError {
        export: export.into(),
        t,
        why: format!("no column `{name}`"),
        row: None,
    })
}

impl Module for Pushes {
    fn policy(&mut self, _: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let rows = b.shape.rows();
        let mut f = Frame::new(rows);
        f.insert("push", vec![b.t as f64; rows]).unwrap();
        Ok(f)
    }

    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        let (d0, d1) = (
            get(b.inputs, "d0", export, b.t)?,
            get(b.inputs, "d1", export, b.t)?,
        );
        let mut outputs = Frame::new(d0.len());
        let x = d0.iter().zip(d1).map(|(a, b)| a + b).collect();
        outputs.insert("x", x).unwrap();
        Ok(BusinessLogicOut {
            state: Frame::new(d0.len()),
            outputs,
            schedule: BTreeMap::new(),
        })
    }
}

fn input<'a>(spec: &'a DecisionSpec, module: &'a mut Pushes) -> RunInput<'a> {
    let fixed = |name: &str| {
        let paths = BTreeMap::from([((name.to_string(), "k1".to_string()), vec![10.0; 4])]);
        Box::new(FixedPaths(paths)) as Box<dyn InputSource>
    };
    RunInput {
        rows: None,
        spec,
        entities: vec!["k1".into()],
        initial: InitialState {
            state: Frame::new(1),
            attributes: Frame::new(1),
            history: BTreeMap::new(),
            forecast: None,
        },
        inputs: BTreeMap::from([("d0".into(), fixed("d0")), ("d1".into(), fixed("d1"))]),
        module,
        hooks: Box::leak(Box::new(NoHooks)),
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets::default(),
    }
}

#[test]
fn a_policy_set_action_drives_its_edges_at_lag_0_and_1() -> Result<(), DecisionError> {
    for declared in [true, false] {
        let mut spec = parse(PUSHES).unwrap();
        if !declared {
            spec.business_logic = None;
        }
        let out = evaluate(input(&spec, &mut Pushes), &[], true)?;
        let detail = &out.detail.unwrap()[0];
        let col = |name: &str| -> Vec<f64> {
            (detail.steps.iter())
                .map(|s| s.inputs.get(name).unwrap()[0])
                .collect()
        };
        // d0 = 10 × (1 + 0.5 × push_t); d1 = 10 × (1 + 0.5 × push_(t−1)), unadjusted at t = 0.
        assert_eq!(col("d0"), [10.0, 15.0, 20.0, 25.0], "declared {declared}");
        assert_eq!(col("d1"), [10.0, 10.0, 15.0, 20.0], "declared {declared}");
        assert_eq!(out.candidates[0].metrics["m"].mean, Some(125.0));
        // A metric may read a policy action the business logic does not.
        assert_eq!(out.candidates[0].metrics["pushed"].mean, Some(6.0));
    }
    Ok(())
}

#[test]
fn an_edge_action_no_policy_sets_is_a_module_error() {
    for declared in [true, false] {
        let mut spec = parse(PUSHES).unwrap();
        if !declared {
            spec.business_logic = None;
        }
        spec.causal[1].1.action = Some("ghost".into());
        match evaluate(input(&spec, &mut Pushes), &[], false).unwrap_err() {
            DecisionError::Module(m) => {
                assert!(m.why.contains("`ghost`") && m.why.contains("before"), "{m}");
                assert_eq!(m.t, 0);
            }
            other => panic!("declared {declared}: expected a Module error, got {other:?}"),
        }
    }
}
