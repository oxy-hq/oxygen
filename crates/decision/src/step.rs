//! The step loop over one struct-of-arrays batch: every candidate × scenario × entity of the
//! batch is a row, and each step calls each policy, the causal graph and the business logic
//! once over all rows (design §4, §4.4b).

use std::collections::BTreeMap;

use crate::DecisionError;
use crate::business_logic::{BusinessLogicEnv, DeclaredBusinessLogic, RunFailure};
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
    let (batch, keep_detail) = (input.batch, input.keep_detail);
    let mut run = Run::new(plan, input)?;
    let mut buf = match batch.per_entity_totals {
        true => plan.metrics.buffer_per_entity(batch.shape),
        false => plan.metrics.buffer(batch.shape),
    };
    let mut sink = open_sink(plan, batch.shape)?;
    let mut detail = keep_detail.then(Detail::default);
    for t in 0..plan.spec.horizon.length {
        match hooks.stop() {
            Some(Stop::Cancelled) => return Err(DecisionError::Cancelled { t }),
            Some(Stop::WallTime) => return Ok(None),
            None => {}
        }
        let record = run.step(t, module, &mut buf, &mut sink)?;
        if let Some(d) = detail.as_mut() {
            d.steps.push(record);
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
    /// `int` / `number` fields, per row.
    state: Frame,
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

impl Run<'_> {
    /// Design §4's order: policies, causal edges, arrivals, business logic, checks, history.
    fn step(
        &mut self,
        t: usize,
        module: &mut dyn Module,
        buf: &mut MetricBuffer,
        sink: &mut Option<Box<dyn RowSink>>,
    ) -> Result<StepRecord, DecisionError> {
        let state_before = self.observed_state();
        let actions = self.policies(t, module, &state_before)?;
        checks::edge_actions(self, &actions, t)?;
        let inputs = self.inputs_at(t, &actions);
        checks::every(self, t, &inputs)?;
        // After the policies, so today's policy still sees these in flight.
        let arrivals: BTreeMap<String, Vec<f64>> = (self.lines.iter())
            .map(|l| (l.clone(), self.delays.take_arrivals(l, t)))
            .collect();
        let outputs = self.business_logic(t, module, &actions, &inputs, &arrivals)?;
        checks::finite(self, t, &outputs)?;
        let state_after = self.observed_state();
        self.lagged.push(&outputs, &state_after, &actions);
        self.history.push(&outputs, &inputs);
        let view = MetricStep {
            t,
            shape: self.batch.shape,
            scenarios: &self.batch.scenarios,
            outputs: &outputs,
            state: &state_after,
            actions: &actions,
            inputs: &inputs,
            attributes: &self.attributes,
            parameters: &self.batch.parameters,
            causal: &self.coef,
        };
        (self.plan.metrics.accumulate(&view, buf)).map_err(|e| self.metric_error(t, e))?;
        if let Some(sink) = sink.as_mut() {
            sink.step(&view).map_err(DecisionError::Measures)?;
        }
        Ok(StepRecord {
            t,
            state_before,
            inputs,
            actions,
            outputs,
            state_after,
        })
    }

    /// The state fields plus each delay line's pending total under the line's name.
    fn observed_state(&self) -> Frame {
        let mut f = self.state.clone();
        for l in &self.lines {
            f.insert(l, self.delays.pending(l))
                .expect("pending has one value per row");
        }
        f
    }

    /// Each policy in declared order, seeing the actions set so far.
    fn policies(
        &self,
        t: usize,
        module: &mut dyn Module,
        state: &Frame,
    ) -> Result<Frame, DecisionError> {
        let mut actions = Frame::new(self.rows);
        for p in &self.plan.spec.policies {
            let batch = PolicyBatch {
                t,
                shape: self.batch.shape,
                entities: self.entities,
                scenarios: &self.batch.scenarios,
                state,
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
    fn inputs_at(&mut self, t: usize, actions: &Frame) -> Frame {
        let shape = self.batch.shape;
        let mut f = Frame::new(self.rows);
        for name in self.plan.spec.inputs.keys() {
            let paths = &self.base[name];
            let col = (0..self.rows)
                .map(|r| {
                    let (_, s, e) = shape.parts(r);
                    paths[s * shape.entities + e][t]
                })
                .collect();
            f.insert(name, col).expect("one value per row");
        }
        let mut carry = std::mem::take(&mut self.carry);
        let past = |name: &str, k: usize| self.past(name, t, k, actions);
        self.plan
            .causal
            .apply(t, &mut f, &self.coef, &past, &mut carry);
        self.carry = carry;
        f
    }

    /// A driver's value `k` steps before `t`, an action edge's action (`k = 0`: this step's,
    /// set by the policies) or its parameter; 0 before step 0.
    fn past(&self, name: &str, t: usize, k: usize, actions: &Frame) -> Vec<f64> {
        if let Some(col) = self.lagged.get(name, k) {
            return col.to_vec();
        }
        if self.lagged.is_action(name) {
            let col = match k {
                0 => actions.get(name),
                _ => self.lagged.action(name, k),
            };
            return col.map_or_else(|| vec![0.0; self.rows], <[f64]>::to_vec);
        }
        match self.batch.parameters.get(name) {
            Some(col) if k <= t => col.to_vec(),
            _ => vec![0.0; self.rows],
        }
    }

    fn business_logic(
        &mut self,
        t: usize,
        module: &mut dyn Module,
        actions: &Frame,
        inputs: &Frame,
        arrivals: &BTreeMap<String, Vec<f64>>,
    ) -> Result<Frame, DecisionError> {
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
                let ran = bl.run_steps(t, &mut self.state, &mut self.delays, arrivals, &env);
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
