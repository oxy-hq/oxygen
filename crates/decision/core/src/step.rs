//! The step loop over one struct-of-arrays batch: every candidate × scenario × entity of the
//! batch is a row, and each step calls each policy, the causal graph and the business logic
//! once over all rows (design §4, §4.4b).
//!
//! The columns a step writes belong to the batch ([`StepColumns`]), and each step writes over
//! the last one's: a step allocates only what a module returns and what an expression's
//! evaluation needs, and copies a step only into the detail a caller keeps (DE-20).

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::DecisionError;
use crate::business_logic::{BusinessLogicEnv, DeclaredBusinessLogic, RunFailure, Written};
use crate::causal::{Carryover, CausalGraph, FloorHits};
use crate::delay::DelayLines;
use crate::frame::{BatchShape, Frame};
use crate::hooks::{NoHooks, RunHooks, Stop};
use crate::metrics::{CompiledMetrics, MetricBuffer, MetricError, MetricStep, ScenarioTotals};
use crate::module::{
    BusinessLogicBatch, Forecast, History, InitialState, Module, ModuleError, PolicyBatch,
};
use crate::rows::{CellTotals, RowSink};
use crate::spec::{DecisionSpec, MetricSpec};

mod checks;
mod history;
mod setup;
#[cfg(test)]
mod tests;

use history::Lagged;

/// Which business logic a run uses. Declared logic arrives already compiled.
pub enum BusinessLogicImpl<'a> {
    Declared(&'a DeclaredBusinessLogic),
    /// The module export to call.
    Coded(&'a str),
}

/// Everything compiled once per run.
pub struct StepPlan<'a> {
    pub spec: &'a DecisionSpec,
    pub business_logic: BusinessLogicImpl<'a>,
    pub causal: &'a CausalGraph,
    pub metrics: &'a CompiledMetrics,
    /// Where every step's rows go for the `measure:` metrics, when the spec has one.
    pub rows: Option<&'a dyn crate::rows::RowSinks>,
}

/// One batch: its row layout, every row's parameter values and the scenario id of each
/// scenario index.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchRun {
    pub shape: BatchShape,
    /// One value per row.
    pub parameters: Frame,
    pub scenarios: Vec<u32>,
    /// Also keep each entity's metric totals ([`BatchOutcome::entity_totals`]): a
    /// per-entity search's contributions.
    pub per_entity_totals: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BatchOutcome {
    pub totals: ScenarioTotals,
    /// Per candidate, per entity, when [`BatchRun::per_entity_totals`]; else empty.
    pub entity_totals: crate::metrics::EntityTotals,
    pub detail: Option<Detail>,
    /// Per candidate and scenario, each `multiply` edge's floored row-steps (non-zero only).
    pub floor_hits: FloorHits,
}

/// Every step of a batch, kept when asked for.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Detail {
    pub steps: Vec<StepRecord>,
}

/// One step over every row. State frames show each delay line as its pending total.
#[derive(Clone, Debug, PartialEq)]
pub struct StepRecord {
    pub t: usize,
    pub state_before: Frame,
    /// Inputs after the causal adjustment.
    pub inputs: Frame,
    pub actions: Frame,
    pub outputs: Frame,
    pub state_after: Frame,
}

/// Step one batch through the horizon.
///
/// `base_inputs` is `[input][scenario index × entities + entity][t]` (as
/// [`crate::inputs::materialize`] lays it out for `batch.scenarios`), shared by every
/// candidate; `coefficients` is one value per scenario index per causal edge.
///
/// # Panics
/// When `entities`, `batch.scenarios` or `batch.parameters` disagree with `batch.shape`:
/// the caller builds all four.
pub fn run_batch(
    plan: &StepPlan,
    module: &mut dyn Module,
    input: &BatchInput,
) -> Result<BatchOutcome, DecisionError> {
    let ran = run_batch_until(plan, module, input, &NoHooks)?;
    Ok(ran.expect("NoHooks never stops"))
}

/// What one batch steps through: the state it starts from, its entities, the base inputs
/// and coefficients every candidate shares, the batch itself, and whether to keep detail.
pub struct BatchInput<'a> {
    pub initial: &'a InitialState,
    pub entities: &'a [String],
    pub base_inputs: &'a BTreeMap<String, Vec<Vec<f64>>>,
    pub coefficients: &'a BTreeMap<String, Vec<f64>>,
    pub batch: &'a BatchRun,
    pub keep_detail: bool,
}

/// [`run_batch`], asking `hooks` before every step whether to stop: `Ok(None)` when out of
/// wall time (the batch is abandoned, nothing of it kept), `Err(Cancelled { t })` when
/// cancelled before step `t`.
pub fn run_batch_until(
    plan: &StepPlan,
    module: &mut dyn Module,
    input: &BatchInput,
    hooks: &dyn RunHooks,
) -> Result<Option<BatchOutcome>, DecisionError> {
    let batch = input.batch;
    let mut run = Run::new(plan, input)?;
    let mut buf = match batch.per_entity_totals {
        true => plan.metrics.buffer_per_entity(batch.shape),
        false => plan.metrics.buffer(batch.shape),
    };
    let mut sink = open_sink(plan, batch.shape)?;
    let mut detail = input.keep_detail.then(Detail::default);
    for t in 0..plan.spec.horizon.length {
        match hooks.stop() {
            Some(Stop::Cancelled) => return Err(DecisionError::Cancelled { t }),
            Some(Stop::WallTime) => return Ok(None),
            None => {}
        }
        let record = run.step(t, module, &mut buf, &mut sink)?;
        if let Some(d) = detail.as_mut() {
            d.steps.extend(record);
        }
    }
    let mut totals = ScenarioTotals::keyed(batch.shape.candidates, &batch.scenarios);
    plan.metrics.fold_into(&buf, &batch.scenarios, &mut totals);
    if let Some(sink) = sink {
        let cells = sink.finish().map_err(DecisionError::Measures)?;
        merge_cells(cells, &batch.scenarios, &mut totals);
    }
    let floor_hits = (plan.causal).floor_hits(&run.carry, batch.shape, &batch.scenarios);
    let entity_totals = plan.metrics.fold_entities(&buf, &batch.scenarios);
    Ok(Some(BatchOutcome {
        totals,
        entity_totals,
        detail,
        floor_hits,
    }))
}

/// The batch's sink, when the spec has a `measure:` metric (`prepare` refused one without).
fn open_sink(
    plan: &StepPlan,
    shape: BatchShape,
) -> Result<Option<Box<dyn RowSink>>, DecisionError> {
    let measures = (plan.spec.metrics.values()).any(|m| matches!(m, MetricSpec::Measure(_)));
    match (measures, plan.rows) {
        (true, Some(rows)) => rows.open(shape).map(Some).map_err(DecisionError::Measures),
        _ => Ok(None),
    }
}

/// A sink's totals into the batch's, by scenario id.
fn merge_cells(cells: CellTotals, scenarios: &[u32], totals: &mut ScenarioTotals) {
    for ((c, s), metrics) in cells {
        let cell = (totals.0.entry(c).or_default())
            .entry(scenarios[s])
            .or_default();
        cell.extend(metrics);
    }
}

/// A batch in flight.
struct Run<'p> {
    plan: &'p StepPlan<'p>,
    batch: &'p BatchRun,
    entities: &'p [String],
    base: &'p BTreeMap<String, Vec<Vec<f64>>>,
    forecast: Option<&'p Forecast>,
    rows: usize,
    keep_detail: bool,
    /// `int` / `number` fields, per row.
    state: Frame,
    /// `state` plus each delay line's pending total under the line's name: what this step's
    /// policies see, then, once the business logic ran, what the next step's will.
    observed: Frame,
    now: StepColumns,
    /// One 0 per row, for a causal edge that reads a step before the first.
    zeros: Vec<f64>,
    delays: DelayLines,
    lines: Vec<String>,
    attributes: Frame,
    /// One column per causal edge, per row.
    coef: Frame,
    history: History,
    lagged: Lagged,
    /// One adstock column per `carryover` edge.
    carry: Carryover,
}

/// The columns a step writes, which the next step writes over.
struct StepColumns {
    /// After the causal adjustment.
    inputs: Frame,
    /// Per delay line, what arrives this step.
    arrivals: BTreeMap<String, Vec<f64>>,
    written: Written,
}

impl Run<'_> {
    /// Design §4's order: policies, causal edges, arrivals, business logic, checks, history.
    /// The step's record when the batch keeps detail.
    fn step(
        &mut self,
        t: usize,
        module: &mut dyn Module,
        buf: &mut MetricBuffer,
        sink: &mut Option<Box<dyn RowSink>>,
    ) -> Result<Option<StepRecord>, DecisionError> {
        let state_before = self.keep_detail.then(|| self.observed.clone());
        let actions = self.policies(t, module)?;
        checks::edge_actions(self, &actions, t)?;
        self.adjust_inputs(t, &actions);
        checks::every(self, t, &self.now.inputs)?;
        // After the policies, so today's policy still sees these in flight.
        for (line, due) in &mut self.now.arrivals {
            self.delays.take_arrivals_into(line, t, due);
        }
        self.business_logic(t, module, &actions)?;
        checks::finite(self, t, &self.now.written.outputs)?;
        self.observe();
        let (inputs, outputs) = (&self.now.inputs, &self.now.written.outputs);
        self.lagged.push(outputs, &self.observed, &actions);
        self.history.push(outputs, inputs);
        let view = MetricStep {
            t,
            shape: self.batch.shape,
            scenarios: &self.batch.scenarios,
            outputs,
            state: &self.observed,
            actions: &actions,
            inputs,
            attributes: &self.attributes,
            parameters: &self.batch.parameters,
            causal: &self.coef,
        };
        (self.plan.metrics.accumulate(&view, buf)).map_err(|e| self.metric_error(t, e))?;
        if let Some(sink) = sink.as_mut() {
            sink.step(&view).map_err(DecisionError::Measures)?;
        }
        Ok(state_before.map(|state_before| StepRecord {
            t,
            state_before,
            inputs: inputs.clone(),
            outputs: outputs.clone(),
            state_after: self.observed.clone(),
            actions,
        }))
    }

    /// Bring `observed` up to date with the state and the delay lines.
    fn observe(&mut self) {
        for name in self.state.names() {
            let col = self.state.get(name).unwrap_or_default();
            self.observed.column_mut(name).copy_from_slice(col);
        }
        for line in &self.lines {
            (self.delays).pending_into(line, self.observed.column_mut(line));
        }
    }

    /// Each policy in declared order, seeing the actions set so far.
    fn policies(&self, t: usize, module: &mut dyn Module) -> Result<Frame, DecisionError> {
        let mut actions = Frame::new(self.rows);
        for p in &self.plan.spec.policies {
            let batch = PolicyBatch {
                t,
                shape: self.batch.shape,
                entities: self.entities,
                scenarios: &self.batch.scenarios,
                state: &self.observed,
                history: &self.history,
                forecast: self.forecast,
                attributes: &self.attributes,
                parameters: &self.batch.parameters,
                actions: &actions,
            };
            let out =
                (module.policy(&p.export, &batch)).map_err(|e| checks::located(self, t, e))?;
            checks::merge_actions(self, &p.export, t, out, &mut actions)?;
        }
        Ok(actions)
    }

    /// Step `t`'s base inputs (shared by every candidate), adjusted by the causal graph.
    fn adjust_inputs(&mut self, t: usize, actions: &Frame) {
        let mut inputs = std::mem::take(&mut self.now.inputs);
        self.gather(t, &mut inputs);
        let mut carry = std::mem::take(&mut self.carry);
        let past = |name: &str, k: usize| self.past(name, (t, k), actions);
        (self.plan.causal).apply(t, &mut inputs, &self.coef, &past, &mut carry);
        self.carry = carry;
        self.now.inputs = inputs;
    }

    /// Step `t`'s base inputs: read once per scenario and entity, across their paths, into
    /// the first candidate's rows, then copied to every other candidate's.
    fn gather(&self, t: usize, inputs: &mut Frame) {
        let shape = self.batch.shape;
        for name in self.plan.spec.inputs.keys() {
            let col = inputs.column_mut(name);
            let block = (shape.scenarios * shape.entities).min(col.len());
            let (first, others) = col.split_at_mut(block);
            for (x, path) in first.iter_mut().zip(&self.base[name]) {
                *x = path[t];
            }
            for other in others.chunks_exact_mut(block.max(1)) {
                other.copy_from_slice(first);
            }
        }
    }

    /// A driver's value `k` steps before `t`, an action edge's action (`k = 0`: this step's,
    /// set by the policies) or its parameter; 0 before step 0.
    fn past<'a>(
        &'a self,
        name: &str,
        (t, k): (usize, usize),
        actions: &'a Frame,
    ) -> Cow<'a, [f64]> {
        let col = if let Some(col) = self.lagged.get(name, k) {
            Some(col)
        } else if self.lagged.is_action(name) {
            match k {
                0 => actions.get(name),
                _ => self.lagged.action(name, k),
            }
        } else {
            self.batch.parameters.get(name).filter(|_| k <= t)
        };
        Cow::Borrowed(col.unwrap_or(&self.zeros))
    }

    /// Runs over `state`, `delays` and this step's outputs in place.
    fn business_logic(
        &mut self,
        t: usize,
        module: &mut dyn Module,
        actions: &Frame,
    ) -> Result<(), DecisionError> {
        let inputs = &self.now.inputs;
        let arrivals = &self.now.arrivals;
        match self.plan.business_logic {
            BusinessLogicImpl::Declared(bl) => {
                checks::action_fields(bl, actions, &self.plan.spec.policies, t)?;
                let env = BusinessLogicEnv {
                    actions,
                    inputs,
                    attributes: &self.attributes,
                    parameters: &self.batch.parameters,
                    causal: &self.coef,
                };
                let (own, written) = ((&mut self.state, &mut self.delays), &mut self.now.written);
                let ran = bl.run_steps(t, own, arrivals, &env, written);
                ran.map_err(|f| match f {
                    RunFailure::Statement(e) => e.into(),
                    RunFailure::Schedule {
                        statement,
                        line,
                        row,
                        why,
                    } => self.schedule_refused(&statement, &line, row, t, why),
                })
            }
            BusinessLogicImpl::Coded(export) => {
                let batch = BusinessLogicBatch {
                    t,
                    shape: self.batch.shape,
                    entities: self.entities,
                    scenarios: &self.batch.scenarios,
                    state: &self.state,
                    actions,
                    inputs,
                    attributes: &self.attributes,
                    parameters: &self.batch.parameters,
                    causal: &self.coef,
                    arrivals,
                };
                let out = (module.business_logic(export, &batch))
                    .map_err(|e| checks::located(self, t, e))?;
                checks::apply_coded(self, export, t, out)
            }
        }
    }

    fn metric_error(&self, t: usize, e: MetricError) -> DecisionError {
        match e {
            MetricError::NonFinite(bad) => {
                let (candidate, scenario, entity) = self.locate(bad.row);
                DecisionError::NonFinite {
                    field: bad.metric,
                    entity,
                    scenario,
                    candidate,
                    t,
                }
            }
            MetricError::MissingAction { metric, action } => {
                let exports: Vec<&str> = (self.plan.spec.policies.iter())
                    .map(|p| p.export.as_str())
                    .collect();
                DecisionError::Module(ModuleError {
                    export: exports.join(", "),
                    t,
                    why: format!(
                        "no policy set action field `{action}`, which metric `{metric}` reads"
                    ),
                    row: None,
                })
            }
        }
    }

    /// A schedule refused on in-batch `row`, located (the candidate is renumbered later).
    fn schedule_refused(
        &self,
        by: &str,
        line: &str,
        row: usize,
        t: usize,
        why: String,
    ) -> DecisionError {
        let (candidate, scenario, entity) = self.locate(row);
        DecisionError::Schedule {
            by: by.into(),
            line: line.into(),
            entity,
            scenario,
            candidate,
            t,
            why,
        }
    }

    /// Row → `(candidate, scenario id, entity key)`, for errors.
    fn locate(&self, row: usize) -> (usize, u32, String) {
        let (c, s, e) = self.batch.shape.parts(row);
        (c, self.batch.scenarios[s], self.entities[e].clone())
    }
}
