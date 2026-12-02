//! Shared fixtures: design §5's BMG walkthrough as a spec, a Rust `Module` with its two
//! policies and coded business logic, its initial state and inputs, and a runner.

use std::collections::{BTreeMap, BTreeSet};

use oxy_decision::business_logic::{BusinessLogicScope, DeclaredBusinessLogic};
use oxy_decision::causal::CausalGraph;
use oxy_decision::frame::{BatchShape, Frame};
use oxy_decision::inputs::{FixedPaths, InputSource, materialize};
use oxy_decision::metrics::CompiledMetrics;
use oxy_decision::module::{
    BusinessLogicBatch, BusinessLogicOut, InitialState, Module, ModuleError, PolicyBatch,
};
use oxy_decision::spec::{self, DecisionSpec, ParameterSpec};
use oxy_decision::step::{BatchOutcome, BatchRun, BusinessLogicImpl, Detail, StepPlan, run_batch};

pub const WALKTHROUGH: &str = r#"
name: bmg_walkthrough
module: functions/bmg.decision.ts
entities: { topic: fba_canada_reorder, key: sku }
horizon: { step: day, length: 6 }
scenarios: 1
seed: 42
inputs:
  demand: { source: custom }
state:
  warehouse: int
  fba: int
  fbm_listed: int
  in_transit: delay
policies:
  - export: shipPolicy
  - export: fbmPolicy
parameters:
  share: { type: number, min: 0, max: 1, default: 0.75 }
  cover_min: { type: int, min: 1, max: 7, default: 3 }
  ship_qty: { type: int, min: 0, max: 500, default: 100 }
  ship_below_cover: { type: int, min: 1, max: 30, default: 7 }
causal:
  returning:
    driver: outputs.unmet
    affects: demand
    lag: 1
    form: add
    source: assumed
    coefficient: 0.625
outputs: [sold_fba, sold_fbm, unmet]
business_logic:
  - "fbm_listed = action.fbm_listed"
  - "warehouse -= ship;  in_transit.schedule(ship, after: 4)"
  - "sold_fba = min(demand, fba);  fba -= sold_fba"
  - "fbm_demand = demand - sold_fba"
  - "sold_fbm = min(fbm_demand, fbm_listed, warehouse);  warehouse -= sold_fbm;  fbm_listed -= sold_fbm"
  - "unmet = fbm_demand - sold_fbm"
  - "fba += in_transit.arrive()"
metrics:
  sold: { sum: "sold_fba + sold_fbm" }
  lost: { sum: "unmet * (1 - causal.returning)" }
  stockout_days: { count_steps: "unmet > 0" }
goal:
  maximize: "p50(sold)"
"#;

/// The coded business logic's export name.
pub const BUSINESS_LOGIC: &str = "businessLogic";

pub const SKU: &str = "72HA-108";

pub fn walkthrough_spec() -> DecisionSpec {
    spec::parse(WALKTHROUGH).unwrap()
}

/// Which business logic a run uses.
#[derive(Clone, Copy, Debug)]
pub enum Logic {
    Declared,
    Coded,
}

/// Warehouse 200, fba 25, fbm_listed 0, nothing in transit; attribute `rate = 10`.
pub fn walkthrough_initial() -> InitialState {
    let mut state = Frame::new(1);
    state.insert("warehouse", vec![200.0]).unwrap();
    state.insert("fba", vec![25.0]).unwrap();
    state.insert("fbm_listed", vec![0.0]).unwrap();
    let mut attributes = Frame::new(1);
    attributes.insert("rate", vec![10.0]).unwrap();
    InitialState {
        state,
        attributes,
        history: BTreeMap::new(),
        forecast: None,
    }
}

/// Demand fixed at `[11, 12, 10, 10, 10, 10]`.
pub fn walkthrough_inputs<'a>() -> BTreeMap<String, Box<dyn InputSource + 'a>> {
    let paths = BTreeMap::from([(
        ("demand".to_string(), SKU.to_string()),
        vec![11.0, 12.0, 10.0, 10.0, 10.0, 10.0],
    )]);
    BTreeMap::from([(
        "demand".to_string(),
        Box::new(FixedPaths(paths)) as Box<dyn InputSource>,
    )])
}

/// Each parameter's spec `default:` on every row.
pub fn default_parameters(spec: &DecisionSpec, rows: usize) -> Frame {
    let mut f = Frame::new(rows);
    for (name, p) in &spec.parameters {
        let v = match p {
            ParameterSpec::Number { default, .. } => *default,
            ParameterSpec::Int { default, .. } => *default as f64,
            ParameterSpec::Bool { default } => f64::from(u8::from(*default)),
            ParameterSpec::Enum { .. } => continue,
        };
        f.insert(name, vec![v; rows]).unwrap();
    }
    f
}

/// Compile the spec's declared business logic against its own names and `initial`'s attributes.
pub fn compile_declared(spec: &DecisionSpec, initial: &InitialState) -> DeclaredBusinessLogic {
    let inputs: Vec<String> = spec.inputs.keys().cloned().collect();
    let attributes: Vec<String> = initial.attributes.names().map(String::from).collect();
    let parameters: Vec<String> = spec.parameters.keys().cloned().collect();
    let causal: Vec<String> = spec.causal.iter().map(|(n, _)| n.clone()).collect();
    let scope = BusinessLogicScope {
        state: &spec.state,
        inputs: &inputs,
        outputs: &spec.outputs,
        attributes: &attributes,
        parameters: &parameters,
        causal: &causal,
    };
    DeclaredBusinessLogic::compile(spec.business_logic.as_ref().unwrap(), &scope).unwrap()
}

/// The walkthrough, one candidate at the spec defaults, keeping the per-step detail.
pub fn run_walkthrough(logic: Logic) -> Detail {
    walkthrough_outcome(logic).detail.unwrap()
}

/// The walkthrough's full outcome: totals and per-step detail.
pub fn walkthrough_outcome(logic: Logic) -> BatchOutcome {
    let spec = walkthrough_spec();
    let initial = walkthrough_initial();
    let entities = vec![SKU.to_string()];
    let scenarios = vec![0];
    let steps = spec.horizon.length;
    let base = materialize(
        &walkthrough_inputs(),
        &entities,
        &scenarios,
        steps,
        spec.seed,
    )
    .unwrap();
    let causal = CausalGraph::compile(&spec, &BTreeMap::new(), &BTreeMap::new()).unwrap();
    let coefficients = causal.sample(spec.seed, &scenarios);
    let declared = compile_declared(&spec, &initial);
    let actions = BTreeSet::from(["ship".to_string(), "fbm_listed".to_string()]);
    let metrics = CompiledMetrics::compile(&spec, &actions).unwrap();
    let plan = StepPlan {
        rows: None,
        spec: &spec,
        business_logic: match logic {
            Logic::Declared => BusinessLogicImpl::Declared(&declared),
            Logic::Coded => BusinessLogicImpl::Coded(BUSINESS_LOGIC),
        },
        causal: &causal,
        metrics: &metrics,
    };
    let shape = BatchShape {
        candidates: 1,
        scenarios: 1,
        entities: 1,
    };
    let batch = BatchRun {
        shape,
        parameters: default_parameters(&spec, shape.rows()),
        scenarios,
        per_entity_totals: false,
    };
    let mut module = Walkthrough;
    let input = oxy_decision::step::BatchInput {
        initial: &initial,
        entities: &entities,
        base_inputs: &base,
        coefficients: &coefficients,
        batch: &batch,
        keep_detail: true,
    };
    let out = run_batch(&plan, &mut module, &input);
    out.unwrap()
}

/// The walkthrough's module: `shipPolicy`, `fbmPolicy` and coded `businessLogic`.
pub struct Walkthrough;

fn column<'f>(f: &'f Frame, name: &str, export: &str, t: usize) -> Result<&'f [f64], ModuleError> {
    f.get(name).ok_or_else(|| ModuleError {
        export: export.into(),
        t,
        why: format!("no column `{name}`"),
        row: None,
    })
}

fn frame(rows: usize, cols: Vec<(&str, Vec<f64>)>) -> Frame {
    let mut f = Frame::new(rows);
    for (name, c) in cols {
        f.insert(name, c).unwrap();
    }
    f
}

impl Walkthrough {
    /// `ship = ship_qty` when cover including transit is under `ship_below_cover` and nothing
    /// is in flight, else 0.
    fn ship(b: &PolicyBatch<'_>, export: &str) -> Result<Frame, ModuleError> {
        let get = |f, n| column(f, n, export, b.t);
        let (fba, transit) = (get(b.state, "fba")?, get(b.state, "in_transit")?);
        let rate = get(b.attributes, "rate")?;
        let (qty, below) = (
            get(b.parameters, "ship_qty")?,
            get(b.parameters, "ship_below_cover")?,
        );
        let ship = (0..fba.len())
            .map(|r| {
                let low = (fba[r] + transit[r]) / rate[r] < below[r];
                if low && transit[r] == 0.0 {
                    qty[r]
                } else {
                    0.0
                }
            })
            .collect();
        Ok(frame(fba.len(), vec![("ship", ship)]))
    }

    /// Out of FBA stock: list `min(round(share × warehouse), 30 × rate)` on FBM; FBA covering
    /// `cover_min` steps: 0; otherwise unchanged.
    fn fbm(b: &PolicyBatch<'_>, export: &str) -> Result<Frame, ModuleError> {
        let get = |f, n| column(f, n, export, b.t);
        let (fba, wh, listed) = (
            get(b.state, "fba")?,
            get(b.state, "warehouse")?,
            get(b.state, "fbm_listed")?,
        );
        let rate = get(b.attributes, "rate")?;
        let (share, cover) = (get(b.parameters, "share")?, get(b.parameters, "cover_min")?);
        let fbm = (0..fba.len())
            .map(|r| match () {
                _ if fba[r] == 0.0 => (share[r] * wh[r]).round().min(30.0 * rate[r]),
                _ if fba[r] / rate[r] >= cover[r] => 0.0,
                _ => listed[r],
            })
            .collect();
        Ok(frame(fba.len(), vec![("fbm_listed", fbm)]))
    }
}

impl Module for Walkthrough {
    fn policy(&mut self, export: &str, batch: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        match export {
            "shipPolicy" => Self::ship(batch, export),
            "fbmPolicy" => Self::fbm(batch, export),
            _ => Err(ModuleError {
                export: export.into(),
                t: batch.t,
                why: "no such export".into(),
                row: None,
            }),
        }
    }

    /// The declared lines, row by row.
    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        let get = |f, n| column(f, n, export, b.t);
        let (ship, action_fbm) = (get(b.actions, "ship")?, get(b.actions, "fbm_listed")?);
        let demand = get(b.inputs, "demand")?;
        let mut wh = get(b.state, "warehouse")?.to_vec();
        let mut fba = get(b.state, "fba")?.to_vec();
        let mut listed = action_fbm.to_vec();
        let arrive = b.arrivals.get("in_transit").ok_or_else(|| ModuleError {
            export: export.into(),
            t: b.t,
            why: "no arrivals for `in_transit`".into(),
            row: None,
        })?;
        let rows = wh.len();
        let (mut sold_fba, mut sold_fbm, mut unmet) =
            (vec![0.0; rows], vec![0.0; rows], vec![0.0; rows]);
        for r in 0..rows {
            wh[r] -= ship[r];
            sold_fba[r] = demand[r].min(fba[r]);
            fba[r] -= sold_fba[r];
            let fbm_demand = demand[r] - sold_fba[r];
            sold_fbm[r] = fbm_demand.min(listed[r]).min(wh[r]);
            wh[r] -= sold_fbm[r];
            listed[r] -= sold_fbm[r];
            unmet[r] = fbm_demand - sold_fbm[r];
            fba[r] += arrive[r];
        }
        Ok(BusinessLogicOut {
            state: frame(
                rows,
                vec![("warehouse", wh), ("fba", fba), ("fbm_listed", listed)],
            ),
            outputs: frame(
                rows,
                vec![
                    ("sold_fba", sold_fba),
                    ("sold_fbm", sold_fbm),
                    ("unmet", unmet),
                ],
            ),
            schedule: BTreeMap::from([(
                "in_transit".to_string(),
                (ship.to_vec(), vec![4.0; rows]),
            )]),
        })
    }
}
