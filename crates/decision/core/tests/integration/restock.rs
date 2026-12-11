//! The design's restock example as a whole run through the public API: one entity,
//! demand 10 a step, lead time 8, 40 in stock. Shipping 150 at t = 0 arrives at t = 8,
//! so 4 steps go short (40 lost) instead of 8 (80 lost) over 12 steps.
//!
//! Design §4.4's conformance test: the declared lines and a coded `businessLogic`
//! mirroring them give the same hand-checked rows, totals and detail.

use std::collections::BTreeMap;

use oxy_decision::module::{BusinessLogicBatch, BusinessLogicOut};
use oxy_decision::{
    Budgets, Candidate, DecisionError, DecisionSpec, Detail, EvaluateResult, Frame, InitialState,
    InputError, InputSource, Module, ModuleError, NoHooks, PolicyBatch, Rng, RunInput, evaluate,
    parse,
};

pub const RESTOCK: &str = r#"
name: restock
module: functions/restock.decision.ts
entities: { topic: skus, key: sku }
horizon: { step: day, length: 12 }
scenarios: 3
seed: 7
inputs:
  demand: { source: custom }
  lead_days: { source: custom }
state:
  warehouse: number
  fba_stock: number
  in_transit: delay
policies:
  - export: restockPolicy
parameters:
  ship_qty: { type: int, min: 0, max: 500, default: 0 }
outputs: [sold, unmet]
business_logic:
  - "warehouse -= ship"
  - "in_transit.schedule(ship, after: lead_days)"
  - "fba_stock += in_transit.arrive()"
  - "sold = min(demand, fba_stock);  fba_stock -= sold"
  - "unmet = demand - sold"
metrics:
  lost: { sum: "unmet" }
goal:
  minimize: "p50(lost)"
"#;

const SKU: &str = "B0-RESTOCK";

/// Which business logic a run uses.
#[derive(Clone, Copy, Debug)]
pub enum Logic {
    Declared,
    Coded,
}

/// Sets action `ship` to parameter `ship_qty` at t = 0 and 0 after. Its coded
/// `businessLogic` is the five declared lines, row by row; the lag is `lead_days`, times
/// parameter `scale` when the spec has one (as its declared line then reads).
pub struct Restock;

fn col<'f>(f: &'f Frame, name: &str, export: &str, t: usize) -> Result<&'f [f64], ModuleError> {
    f.get(name).ok_or_else(|| ModuleError {
        export: export.into(),
        t,
        why: format!("no column `{name}`"),
        row: None,
    })
}

impl Module for Restock {
    fn policy(&mut self, export: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let qty = col(b.parameters, "ship_qty", export, b.t)?;
        let ship = qty
            .iter()
            .map(|q| if b.t == 0 { *q } else { 0.0 })
            .collect();
        let mut f = Frame::new(qty.len());
        f.insert("ship", ship).unwrap();
        Ok(f)
    }

    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        let get = |f, n| col(f, n, export, b.t);
        let (ship, demand, lead) = (
            get(b.actions, "ship")?,
            get(b.inputs, "demand")?,
            get(b.inputs, "lead_days")?,
        );
        let mut warehouse = get(b.state, "warehouse")?.to_vec();
        let mut stock = get(b.state, "fba_stock")?.to_vec();
        let arrive = b.arrivals.get("in_transit").ok_or_else(|| ModuleError {
            export: export.into(),
            t: b.t,
            why: "no arrivals for `in_transit`".into(),
            row: None,
        })?;
        let rows = ship.len();
        let scale = b.parameters.get("scale");
        let lag: Vec<f64> = (0..rows)
            .map(|r| lead[r] * scale.map_or(1.0, |s| s[r]))
            .collect();
        let (mut sold, mut unmet) = (vec![0.0; rows], vec![0.0; rows]);
        for r in 0..rows {
            warehouse[r] -= ship[r];
            stock[r] += arrive[r];
            sold[r] = demand[r].min(stock[r]);
            stock[r] -= sold[r];
            unmet[r] = demand[r] - sold[r];
        }
        let frame = |cols: Vec<(&str, Vec<f64>)>| {
            let mut f = Frame::new(rows);
            cols.into_iter().for_each(|(n, c)| f.insert(n, c).unwrap());
            f
        };
        Ok(BusinessLogicOut {
            state: frame(vec![("warehouse", warehouse), ("fba_stock", stock)]),
            outputs: frame(vec![("sold", sold), ("unmet", unmet)]),
            schedule: BTreeMap::from([("in_transit".to_string(), (ship.to_vec(), lag))]),
        })
    }
}

/// Each input's value per `(entity, scenario)`, the same on every step.
pub struct PerCell(pub fn(&str, u32) -> f64);

impl InputSource for PerCell {
    fn path(
        &self,
        _: &str,
        entity: &str,
        s: u32,
        _: &mut Rng,
        n: usize,
    ) -> Result<Vec<f64>, InputError> {
        Ok(vec![(self.0)(entity, s); n])
    }
}

/// Warehouse 1000 and stock 40 for every entity.
pub fn initial(entities: usize) -> InitialState {
    let mut state = Frame::new(entities);
    state.insert("warehouse", vec![1000.0; entities]).unwrap();
    state.insert("fba_stock", vec![40.0; entities]).unwrap();
    InitialState {
        state,
        attributes: Frame::new(entities),
        history: BTreeMap::new(),
        forecast: None,
    }
}

/// The spec under `logic`: coded drops the declared lines, so `businessLogic` runs.
pub fn spec_for(yaml: &str, logic: Logic) -> DecisionSpec {
    let mut spec = parse(yaml).unwrap();
    if let Logic::Coded = logic {
        spec.business_logic = None;
    }
    spec
}

pub fn ship(q: f64) -> Candidate {
    Candidate::from([("ship_qty".to_string(), q)])
}

/// Demand 10 and lead time `lead` on every step.
fn run(logic: Logic, lead: fn(&str, u32) -> f64, cands: &[Candidate]) -> EvaluateResult {
    let spec = spec_for(RESTOCK, logic);
    let mut module = Restock;
    let input = RunInput {
        rows: None,
        spec: &spec,
        entities: vec![SKU.to_string()],
        initial: initial(1),
        inputs: BTreeMap::from([
            (
                "demand".to_string(),
                Box::new(PerCell(|_, _| 10.0)) as Box<dyn InputSource>,
            ),
            (
                "lead_days".to_string(),
                Box::new(PerCell(lead)) as Box<dyn InputSource>,
            ),
        ]),
        module: &mut module,
        hooks: &mut NoHooks,
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets::default(),
    };
    evaluate(input, cands, true).unwrap()
}

/// `(sold, unmet)` per step of scenario 0.
fn rows(d: &Detail) -> Vec<(f64, f64)> {
    let at = |f: &Frame, n: &str| f.get(n).unwrap()[0];
    (d.steps.iter())
        .map(|s| (at(&s.outputs, "sold"), at(&s.outputs, "unmet")))
        .collect()
}

#[test]
fn restock_evaluates_through_the_public_api() -> Result<(), DecisionError> {
    let result = run(Logic::Declared, |_, _| 8.0, &[ship(0.0), ship(150.0)]);
    let lost: Vec<(f64, Option<f64>)> = (result.candidates.iter())
        .map(|c| (c.candidate["ship_qty"], c.metrics["lost"].mean))
        .collect();
    // The baseline (spec default 0) first, then the two candidates.
    assert_eq!(
        lost,
        [(0.0, Some(80.0)), (0.0, Some(80.0)), (150.0, Some(40.0))]
    );
    assert_eq!(
        result.candidates[2].metrics["lost"].quantiles["p50"],
        Some(40.0)
    );
    let diff = &result.candidates[2].vs_baseline;
    assert_eq!(diff.len(), 1);
    assert_eq!(
        (diff[0].metric.as_str(), diff[0].mean_diff),
        ("lost", Some(-40.0))
    );
    // Minimizing: the score is the negated goal, higher is better.
    assert_eq!(result.candidates[2].score.value, Some(-40.0));
    Ok(())
}

/// The hand-checked rows and totals, for declared and coded business logic alike, and the
/// two runs' detail identical.
#[test]
fn declared_and_coded_restock_conform() {
    let mut details = vec![];
    for logic in [Logic::Declared, Logic::Coded] {
        let lag8 = run(logic, |_, _| 8.0, &[ship(150.0)]);
        let lag5 = run(logic, |_, _| 5.0, &[ship(150.0)]);
        let (d8, d5) = (lag8.detail.clone().unwrap(), lag5.detail.clone().unwrap());
        let (none, ship8, ship5) = (rows(&d8[0]), rows(&d8[1]), rows(&d5[1]));
        // No restock: 40 in stock sells out by day 4, then every step goes short.
        assert_eq!(none[..4], [(10.0, 0.0); 4], "{logic:?}");
        assert_eq!(none[4..], [(0.0, 10.0); 8], "{logic:?}");
        // Ship 150, lag 8: short on t = 4..8, the shipment sells from t = 8.
        assert_eq!(ship8[4..8], [(0.0, 10.0); 4], "{logic:?}");
        assert_eq!(ship8[8], (10.0, 0.0), "{logic:?}");
        assert_eq!(ship8.iter().map(|r| r.1).sum::<f64>(), 40.0, "{logic:?}");
        // Ship 150, lag 5: short on t = 4 only.
        assert_eq!(ship5[4], (0.0, 10.0), "{logic:?}");
        assert_eq!(ship5[5], (10.0, 0.0), "{logic:?}");
        assert_eq!(ship5.iter().map(|r| r.1).sum::<f64>(), 10.0, "{logic:?}");
        let lost = |r: &EvaluateResult, i: usize| r.candidates[i].metrics["lost"].mean;
        assert_eq!((lost(&lag8, 0), lost(&lag8, 1)), (Some(80.0), Some(40.0)));
        assert_eq!(lost(&lag5, 1), Some(10.0), "{logic:?}");
        details.push((d8, d5));
    }
    assert!(details[0] == details[1], "declared detail == coded detail");
}
