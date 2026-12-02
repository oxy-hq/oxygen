//! The module a decision model runs: its policies and, optionally, its coded business
//! logic. Phase 2 implements [`Module`] on a V8 isolate; tests implement it in Rust.

use std::collections::BTreeMap;

use crate::frame::{BatchShape, Frame};

/// What phase 2 implements on V8: named exports called once per step over a whole batch.
pub trait Module {
    /// The action columns `export` sets, one value per row.
    fn policy(&mut self, export: &str, batch: &PolicyBatch<'_>) -> Result<Frame, ModuleError>;

    /// Coded business logic: the next state, this step's outputs and what to put in flight.
    fn business_logic(
        &mut self,
        export: &str,
        batch: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError>;
}

/// An export failed, or returned something the engine cannot use.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("module export `{export}` at step {t}: {why}")]
pub struct ModuleError {
    pub export: String,
    pub t: usize,
    pub why: String,
    /// The in-batch row the export failed on, when it said (a TS `DecisionRowError`); the
    /// engine reports it as `DecisionError::ModuleAt`, located by entity, scenario and
    /// candidate.
    pub row: Option<usize>,
}

/// What a policy sees at step `t`. No inputs field: a policy cannot see the scenario's
/// realized values (design §4.5).
pub struct PolicyBatch<'a> {
    pub t: usize,
    pub shape: BatchShape,
    /// Who the rows are: row `r` is entity `entities[e]` in scenario `scenarios[s]`, with
    /// `(_, s, e) = shape.parts(r)`. A module's own randomness is keyed by them (review M3).
    pub entities: &'a [String],
    pub scenarios: &'a [u32],
    /// State fields, and each delay line as its pending total, so in-flight quantities show.
    pub state: &'a Frame,
    pub history: &'a History,
    pub forecast: Option<&'a Forecast>,
    pub attributes: &'a Frame,
    pub parameters: &'a Frame,
    /// Action fields set by earlier policies this step.
    pub actions: &'a Frame,
}

/// What coded business logic sees at step `t`. `state` holds the `int` / `number` fields
/// only; delay lines are read through `arrivals` and written through
/// [`BusinessLogicOut::schedule`], as in declared business logic.
pub struct BusinessLogicBatch<'a> {
    pub t: usize,
    pub shape: BatchShape,
    /// Who the rows are: row `r` is entity `entities[e]` in scenario `scenarios[s]`, with
    /// `(_, s, e) = shape.parts(r)`. A module's own randomness is keyed by them (review M3).
    pub entities: &'a [String],
    pub scenarios: &'a [u32],
    pub state: &'a Frame,
    pub actions: &'a Frame,
    /// Inputs after this step's causal adjustment.
    pub inputs: &'a Frame,
    pub attributes: &'a Frame,
    pub parameters: &'a Frame,
    /// Each causal edge's sampled coefficient, per row.
    pub causal: &'a Frame,
    /// Per delay line, what arrives this step.
    pub arrivals: &'a BTreeMap<String, Vec<f64>>,
}

/// Coded business logic's result: every `int` / `number` state field, every output, and
/// per delay line the `(qty, lag)` columns to put in flight.
pub struct BusinessLogicOut {
    pub state: Frame,
    pub outputs: Frame,
    pub schedule: BTreeMap<String, (Vec<f64>, Vec<f64>)>,
}

/// The trailing window of each declared `history.series`, per row.
#[derive(Clone, Debug, PartialEq)]
pub struct History {
    pub length: usize,
    /// `[row * length + k]`, `k = 0` oldest.
    pub series: BTreeMap<String, Vec<f64>>,
    /// Per row, how many of the `length` values are real rather than padding.
    pub known: Vec<u32>,
}

/// A forecast view frozen at t0, passed to policies as is.
#[derive(Clone, Debug, PartialEq)]
pub struct Forecast {
    pub steps: usize,
    /// `[entity * steps + k]`.
    pub series: BTreeMap<String, Vec<f64>>,
}

/// Where a run starts, per entity (from the module's `initialState`).
#[derive(Clone, Debug, PartialEq)]
pub struct InitialState {
    /// `int` / `number` state fields, one row per entity. Delay lines start empty.
    pub state: Frame,
    /// One row per entity.
    pub attributes: Frame,
    /// Series → per entity, most recent value last.
    pub history: BTreeMap<String, Vec<Vec<f64>>>,
    pub forecast: Option<Forecast>,
}
