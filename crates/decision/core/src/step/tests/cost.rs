//! What one step costs, and that its numbers do not move (DE-20): a stocking model using every
//! part of the loop (delay lines, history, each kind of causal edge, metrics), under declared
//! and coded business logic.

use std::collections::BTreeSet;

use super::*;
use crate::alloc_count::{Allocs, counted, uncounted};
use crate::frame::PARTS_CALLS;

const LOGIC: [&str; 4] = [
    "pipeline.schedule(action.order, after: lead)",
    "stock += pipeline.arrive()",
    "sold = min(demand, stock);  stock -= sold",
    "unmet = demand - sold",
];

fn stocking(steps: usize) -> DecisionSpec {
    let logic: String = LOGIC.iter().map(|l| format!("\n  - \"{l}\"")).collect();
    spec::parse(&format!(
        r#"
name: stocking
module: functions/stocking.decision.ts
entities: {{ topic: t, key: k }}
horizon: {{ step: day, length: {steps} }}
scenarios: 1
seed: 1
inputs:
  demand: {{ source: custom }}
  price: {{ source: custom }}
  lead: {{ source: custom }}
state: {{ stock: number, pipeline: delay }}
history: {{ length: 7, series: [sold, demand] }}
policies: [{{ export: order }}, {{ export: push }}]
parameters:
  order_qty: {{ type: number, min: 0, max: 50, default: 20 }}
causal:
  returning: {{ driver: outputs.unmet, affects: demand, lag: 1, form: add, source: assumed, coefficient: 0.3 }}
  shelf: {{ driver: state.stock, affects: demand, lag: 3, form: multiply, at: 40, source: assumed, coefficient: 0.1 }}
  promo: {{ action: push, affects: demand, lag: 0, form: multiply, source: assumed, coefficient: 0.1 }}
  halo: {{ action: push, affects: price, lag: 2, form: multiply, source: assumed, coefficient: -0.6, across: {{ group_by: family, of: others }} }}
  ads: {{ action: push, affects: price, lag: 1, form: multiply, carryover: 1, source: assumed, coefficient: 0.2 }}
  depth: {{ action: order_qty, affects: price, lag: 1, form: multiply, at: 100, source: assumed, coefficient: 0.05 }}
outputs: [sold, unmet]
business_logic:{logic}
metrics:
  units: {{ sum: "sold" }}
  short_days: {{ count_steps: "unmet > 0" }}
  revenue: {{ sum: "sold * price" }}
goal: {{ maximize: "p50(units)" }}
"#
    ))
    .unwrap()
}

/// Orders `order_qty` when stock and pipeline are under four days of recent sales. Its own
/// allocations are not counted.
struct Stocking;

impl Module for Stocking {
    fn policy(&mut self, export: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        uncounted(|| {
            let rows = b.shape.rows();
            let mut out = Frame::new(rows);
            let col = |f: &'_ Frame, n: &str| f.get(n).unwrap().to_vec();
            if export == "push" {
                let order = col(b.actions, "order");
                let push = order.iter().map(|o| 0.7 * (b.t % 4) as f64 + 0.01 * o);
                out.insert("push", push.collect()).unwrap();
                return Ok(out);
            }
            let (stock, pipe) = (col(b.state, "stock"), col(b.state, "pipeline"));
            let (qty, sold) = (col(b.parameters, "order_qty"), &b.history.series["sold"]);
            let order = (0..rows).map(|r| {
                let recent: f64 = sold[r * 7..(r + 1) * 7].iter().sum();
                match stock[r] + pipe[r] < recent * 4.0 / 7.0 + 25.0 {
                    true => qty[r],
                    false => 0.0,
                }
            });
            out.insert("order", order.collect()).unwrap();
            Ok(out)
        })
    }

    /// [`LOGIC`], row by row.
    fn business_logic(
        &mut self,
        _: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        uncounted(|| {
            let rows = b.shape.rows();
            let arrived = &b.arrivals["pipeline"];
            let mut stock = b.state.get("stock").unwrap().to_vec();
            let (mut sold, mut unmet) = (vec![0.0; rows], vec![0.0; rows]);
            let demand = b.inputs.get("demand").unwrap();
            for r in 0..rows {
                stock[r] += arrived[r];
                sold[r] = demand[r].min(stock[r]);
                stock[r] -= sold[r];
                unmet[r] = demand[r] - sold[r];
            }
            let (mut state, mut outputs) = (Frame::new(rows), Frame::new(rows));
            state.insert("stock", stock).unwrap();
            outputs.insert("sold", sold).unwrap();
            outputs.insert("unmet", unmet).unwrap();
            let order = b.actions.get("order").unwrap().to_vec();
            let lead = b.inputs.get("lead").unwrap().to_vec();
            Ok(BusinessLogicOut {
                state,
                outputs,
                schedule: BTreeMap::from([("pipeline".into(), (order, lead))]),
            })
        })
    }
}

/// Lead time of path `i` at step `t`.
type Lead = fn(usize, usize) -> f64;

fn stocking_logic(spec: &DecisionSpec) -> DeclaredBusinessLogic {
    let names = |m: Vec<&str>| m.into_iter().map(String::from).collect::<Vec<_>>();
    let scope = BusinessLogicScope {
        state: &spec.state,
        inputs: &names(spec.inputs.keys().map(String::as_str).collect()),
        outputs: &spec.outputs,
        attributes: &names(vec!["family"]),
        parameters: &names(vec!["order_qty"]),
        causal: &names(spec.causal.iter().map(|(n, _)| n.as_str()).collect()),
    };
    DeclaredBusinessLogic::compile(spec.business_logic.as_ref().unwrap(), &scope).unwrap()
}

/// Stock on hand and two families, over `e` entities.
fn stocked(e: usize) -> InitialState {
    let mut initial = InitialState {
        state: Frame::new(e),
        attributes: Frame::new(e),
        history: BTreeMap::new(),
        forecast: None,
    };
    let per_entity = |f: fn(usize) -> f64| (0..e).map(f).collect::<Vec<_>>();
    let stock = per_entity(|i| 30.0 + 0.1 * i as f64);
    initial.state.insert("stock", stock).unwrap();
    let family = per_entity(|i| (i % 2) as f64);
    initial.attributes.insert("family", family).unwrap();
    initial
}

/// Every input's value on each of `paths` scenario × entity paths at each step.
fn base_paths(paths: usize, steps: usize, lead: Lead) -> BTreeMap<String, Vec<Vec<f64>>> {
    let each = |f: Lead| -> Vec<Vec<f64>> {
        (0..paths)
            .map(|i| (0..steps).map(|t| f(i, t)).collect())
            .collect()
    };
    BTreeMap::from([
        (
            "demand".to_string(),
            each(|i, t| 7.0 + 0.37 * ((i * 7 + t * 3) % 11) as f64),
        ),
        (
            "price".to_string(),
            each(|i, t| 4.0 + 0.13 * ((i * 5 + t) % 7) as f64),
        ),
        ("lead".to_string(), each(lead)),
    ])
}

/// One batch of [`stocking`], its allocations counted: large is one value per row.
fn run_stocking(
    (shape, steps): (BatchShape, usize),
    lead: Lead,
    coded: bool,
    keep_detail: bool,
) -> (BatchOutcome, Allocs) {
    let spec = stocking(steps);
    let bl = stocking_logic(&spec);
    let causal = CausalGraph::compile(&spec, &BTreeMap::new(), &BTreeMap::new()).unwrap();
    let actions = BTreeSet::from(["order".to_string(), "push".to_string()]);
    let metrics = CompiledMetrics::compile(&spec, &actions).unwrap();
    let plan = StepPlan {
        rows: None,
        spec: &spec,
        business_logic: match coded {
            true => BusinessLogicImpl::Coded("businessLogic"),
            false => BusinessLogicImpl::Declared(&bl),
        },
        causal: &causal,
        metrics: &metrics,
    };
    let e = shape.entities;
    let initial = stocked(e);
    let base = base_paths(shape.scenarios * e, steps, lead);
    let scenarios: Vec<u32> = (0..shape.scenarios as u32).collect();
    let coefficients = causal.sample(spec.seed, &scenarios);
    let mut parameters = Frame::new(shape.rows());
    let qty = (0..shape.rows()).map(|r| 11.1 + 9.7 * shape.parts(r).0 as f64);
    parameters.insert("order_qty", qty.collect()).unwrap();
    let batch = BatchRun {
        shape,
        parameters,
        scenarios,
        per_entity_totals: false,
    };
    let entities: Vec<String> = (0..e).map(|i| format!("e{i}")).collect();
    let input = BatchInput {
        initial: &initial,
        entities: &entities,
        base_inputs: &base,
        coefficients: &coefficients,
        batch: &batch,
        keep_detail,
    };
    let row_sized = shape.rows() * size_of::<f64>();
    let (out, allocs) = counted(row_sized, || run_batch(&plan, &mut Stocking, &input));
    (out.unwrap(), allocs)
}

const fn shape(candidates: usize, scenarios: usize, entities: usize) -> BatchShape {
    BatchShape {
        candidates,
        scenarios,
        entities,
    }
}

/// FNV-1a over every bit of every frame of every step, then the totals and floor counts.
fn fingerprint(out: &BatchOutcome) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for s in &out.detail.as_ref().unwrap().steps {
        for f in [
            &s.state_before,
            &s.inputs,
            &s.actions,
            &s.outputs,
            &s.state_after,
        ] {
            for name in f.names() {
                eat(name.as_bytes());
                for v in f.get(name).unwrap() {
                    eat(&v.to_bits().to_le_bytes());
                }
            }
        }
    }
    eat(format!("{:?} {:?}", out.totals, out.floor_hits).as_bytes());
    h
}

/// [`every_bit_of_a_run_is_unchanged`]'s run, declared and coded alike.
const BITS: u64 = 231_313_900_910_655_130;

/// Recorded from the loop as it was before DE-20 (fresh buffers, `BTreeMap` delay lines):
/// every bit the same, the sign of a zero included. Lead times differ by row, and some
/// outlast the delay ring's window. If a deliberate change to the engine's arithmetic moves
/// it, record the new value and say so in the PR.
#[test]
fn every_bit_of_a_run_is_unchanged() {
    let lead: Lead = |i, t| match (i + t) % 13 {
        0 => 70.0,
        1 => 1e12,
        _ => ((i * 5 + t) % 9 + 1) as f64,
    };
    let run = |coded| run_stocking((shape(2, 3, 4), 90), lead, coded, true).0;
    let (declared, coded) = (run(false), run(true));
    assert!(!declared.floor_hits.is_empty(), "no factor was floored");
    let bits = (fingerprint(&declared), fingerprint(&coded));
    assert_eq!(bits, (BITS, BITS), "(declared, coded)");
}

/// Allocations one more step costs, once the buffers are warm.
fn per_step(shape: BatchShape, coded: bool) -> Allocs {
    let of = |steps| run_stocking((shape, steps), |_, _| 3.0, coded, false).1;
    let (short, long) = (of(20), of(50));
    let each = |long: u64, short: u64| (long - short).div_ceil(30);
    Allocs {
        all: each(long.all, short.all),
        large: each(long.large, short.large),
    }
}

/// The buffers are the batch's, not the step's. What is left is the expression
/// evaluator's (`oxy_decision_wire::expr`), one per name or number in an expression: the
/// declared logic's and the metrics'.
#[test]
fn a_step_allocates_no_buffer_of_its_own() {
    let (small, big) = (shape(2, 5, 4), shape(4, 25, 20));
    let cost = |shape| (per_step(shape, false), per_step(shape, true));
    let (declared, coded) = cost(big);
    // 8 names and numbers in the logic's expressions, 5 in the metrics'. Before DE-20: 38 and
    // 30, and one more allocation per row.
    assert_eq!((declared.large, coded.large), (13, 5), "row-sized buffers");
    assert_eq!(
        (declared, coded),
        cost(small),
        "a step's cost grows with rows"
    );
}

/// Base inputs are gathered once per scenario × entity and copied to each candidate, so a
/// step locates no row (DE-20; the setup does, once).
#[test]
fn a_step_does_not_locate_each_row() {
    let calls = |steps| {
        PARTS_CALLS.set(0);
        run_stocking((shape(3, 4, 5), steps), |_, _| 3.0, false, false);
        PARTS_CALLS.get()
    };
    assert_eq!(calls(40), calls(10));
}
