//! Building a batch's starting point: per-entity frames broadcast to rows, base inputs and
//! coefficients checked, delay lines empty, the history window seeded.

use std::collections::BTreeMap;

use super::history::{self, Lagged};
use super::{BatchInput, Run, StepColumns, StepPlan};
use crate::DecisionError;
use crate::business_logic::Written;
use crate::delay::DelayLines;
use crate::frame::{BatchShape, Frame};
use crate::inputs::InputError;
use crate::module::{InitialState, ModuleError};
use crate::spec::StateType;

impl<'p> Run<'p> {
    pub(super) fn new(
        plan: &'p StepPlan<'p>,
        input: &BatchInput<'p>,
    ) -> Result<Self, DecisionError> {
        let BatchInput {
            initial,
            entities,
            base_inputs: base,
            coefficients,
            batch,
            keep_detail,
        } = *input;
        let shape = batch.shape;
        let rows = shape.rows();
        assert_eq!(entities.len(), shape.entities, "entities vs batch shape");
        assert_eq!(
            batch.scenarios.len(),
            shape.scenarios,
            "scenarios vs batch shape"
        );
        assert_eq!(
            batch.parameters.len(),
            rows,
            "parameter rows vs batch shape"
        );
        check_initial_state(plan, initial, shape)?;
        check_base_inputs(plan, entities, base, shape)?;
        let lines: Vec<String> = (plan.spec.state.iter())
            .filter(|(_, ty)| **ty == StateType::Delay)
            .map(|(n, _)| n.clone())
            .collect();
        let arrivals = lines.iter().map(|l| (l.clone(), vec![0.0; rows]));
        let mut run = Self {
            plan,
            batch,
            entities,
            base,
            forecast: initial.forecast.as_ref(),
            rows,
            keep_detail,
            observed: Frame::new(rows),
            now: StepColumns {
                inputs: Frame::new(rows),
                arrivals: arrivals.collect(),
                written: Written::new(rows),
            },
            zeros: vec![0.0; rows],
            state: broadcast(&initial.state, shape),
            delays: DelayLines::new(&lines, rows),
            lines,
            attributes: broadcast(&initial.attributes, shape),
            coef: coefficient_frame(plan, coefficients, shape)?,
            history: history::seed(plan.spec.history.as_ref(), &initial.history, shape)?,
            lagged: Lagged::new(plan.causal, &plan.spec.parameters),
            carry: (plan.causal)
                .grouped(plan.causal.carryover(rows), &initial.attributes)
                .map_err(refuse)?,
        };
        super::checks::start(&run)?;
        run.observe();
        Ok(run)
    }
}

fn refuse(why: String) -> ModuleError {
    ModuleError {
        export: "initialState".into(),
        t: 0,
        why,
        row: None,
    }
}

/// One row per entity, a column for every `int` / `number` field and none for anything else
/// (delay lines start empty).
fn check_initial_state(
    plan: &StepPlan,
    initial: &InitialState,
    shape: BatchShape,
) -> Result<(), ModuleError> {
    let state = &plan.spec.state;
    for (what, f) in [
        ("state", &initial.state),
        ("attributes", &initial.attributes),
    ] {
        if f.names().next().is_some() && f.len() != shape.entities {
            return Err(refuse(format!(
                "{what} has {} rows, expected one per entity ({})",
                f.len(),
                shape.entities
            )));
        }
    }
    for (name, ty) in state {
        if *ty != StateType::Delay && initial.state.get(name).is_none() {
            return Err(refuse(format!("no value for state field `{name}`")));
        }
    }
    for name in initial.state.names() {
        match state.get(name) {
            None => return Err(refuse(format!("`{name}` is not a declared state field"))),
            Some(StateType::Delay) => {
                return Err(refuse(format!(
                    "delay line `{name}` starts empty; it takes no initial value"
                )));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Every declared input has a path of `horizon.length` values per scenario × entity.
fn check_base_inputs(
    plan: &StepPlan,
    entities: &[String],
    base: &BTreeMap<String, Vec<Vec<f64>>>,
    shape: BatchShape,
) -> Result<(), InputError> {
    let steps = plan.spec.horizon.length;
    let want = shape.scenarios * shape.entities;
    for name in plan.spec.inputs.keys() {
        let err = |e: usize, why: String| InputError {
            input: name.clone(),
            entity: entities.get(e).cloned().unwrap_or_default(),
            why,
        };
        let paths = base
            .get(name)
            .ok_or_else(|| err(0, "no base path supplied".into()))?;
        if paths.len() != want {
            return Err(err(0, format!("{} paths, expected {want}", paths.len())));
        }
        if let Some(i) = paths.iter().position(|p| p.len() != steps) {
            let why = format!("path has {} values, expected {steps}", paths[i].len());
            return Err(err(i % shape.entities, why));
        }
    }
    Ok(())
}

/// Each edge's per-scenario coefficient on every row of that scenario.
fn coefficient_frame(
    plan: &StepPlan,
    coefficients: &BTreeMap<String, Vec<f64>>,
    shape: BatchShape,
) -> Result<Frame, DecisionError> {
    let mut f = Frame::new(shape.rows());
    for name in plan.causal.edge_names() {
        let per_scenario = coefficients
            .get(name)
            .filter(|c| c.len() == shape.scenarios)
            .ok_or_else(|| DecisionError::UnresolvedEdge(name.to_string()))?;
        let col = (0..shape.rows())
            .map(|r| per_scenario[shape.parts(r).1])
            .collect();
        f.insert(name, col).expect("one value per row");
    }
    Ok(f)
}

/// A per-entity frame on every row; an empty one stays empty.
fn broadcast(per_entity: &Frame, shape: BatchShape) -> Frame {
    let mut f = Frame::new(shape.rows());
    for name in per_entity.names() {
        let col = per_entity.get(name).unwrap_or_default();
        let rows = (0..shape.rows()).map(|r| col[shape.parts(r).2]).collect();
        f.insert(name, rows).expect("one value per row");
    }
    f
}
