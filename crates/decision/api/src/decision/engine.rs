//! The engine's part of a run, on a blocking thread (every module call blocks), and how the
//! way it ended maps onto the run's terminal status.

use std::cell::RefCell;
use std::collections::BTreeMap;

use oxy_decision::causal::CoefficientRange;
use oxy_decision::spec::InputSourceKind;
use oxy_decision::{
    Budgets, Candidate, DecisionError, DecisionSpec, EvaluateResult, Forecast, InitialState,
    InputSource, Module, OptimizeResult, Partial, RunInput, Stop, evaluate, optimize, replay,
};
use oxy_surface_core::decision_seam::{DecisionCallError, DecisionModuleSession};
use serde_json::Value;

use super::caps::Caps;
use super::codec::{self, Contract, CurrentParameters};
use super::hooks::DbHooks;
use super::inputs::BuiltSource;
use super::measures::MeasureRows;
use super::module::{IsolateModule, SamplerSource};
use super::payload::Mode;
use oxy_decision::rows::RowSinks;

/// What the engine needs besides the session and the hooks.
pub struct EngineArgs {
    pub spec: DecisionSpec,
    pub entities: Vec<String>,
    pub initial: Value,
    pub current: CurrentParameters,
    pub mode: Mode,
    pub candidates: Vec<Candidate>,
    /// Whether the run's detail rows are read ([`super::airdynamic_record::reads_rows`]).
    pub keep_detail: bool,
    pub caps: Caps,
    /// The platform inputs' sources, built from the semantic layer before the run
    /// (`inputs::build`), or every input's actuals for a backtest (`backtest`); an input
    /// with none here is `custom` and comes from the module's `sampler`.
    pub sources: BTreeMap<String, BuiltSource>,
    /// What the platform inputs say the future is as of t0 (`inputs::view`); policies see
    /// it unless `initialState` returned a forecast of its own.
    pub forecast: Option<Forecast>,
    /// The `measure:` metrics, evaluated over every batch's simulated rows.
    pub measures: Option<MeasureRows>,
    /// The `fitted` / `measured` edges' coefficients (`inputs::edges`).
    pub external_coefficients: BTreeMap<String, CoefficientRange>,
    /// A backtest's observed actions: replayed in place of the policy's where recorded.
    pub observed: oxy_decision::observed::ObservedActions,
}

/// The forecast policies see: the module's own when `initialState` returned one (it wins
/// wholesale, nothing is merged), else the platform inputs' frozen view.
pub fn seed_forecast(initial: &mut InitialState, frozen: Option<Forecast>) {
    if initial.forecast.is_none() {
        initial.forecast = frozen;
    }
}

pub enum EngineEnd {
    Evaluated(EvaluateResult),
    /// Boxed: an optimize result is several times an evaluate result.
    Optimized(Box<OptimizeResult>),
}

impl EngineEnd {
    pub fn partial(&self) -> Option<Partial> {
        match self {
            Self::Evaluated(r) => r.partial,
            Self::Optimized(r) => r.partial,
        }
    }

    /// Per `multiply` causal edge, the row-steps floored at 0.
    pub fn causal_floor_hits(&self) -> &BTreeMap<String, u64> {
        match self {
            Self::Evaluated(r) => &r.causal_floor_hits,
            Self::Optimized(r) => &r.causal_floor_hits,
        }
    }
}

/// The run could not start (a loader answer that does not decode, an input this phase
/// cannot sample), or the engine said no.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("{0}")]
    Setup(String),
    #[error(transparent)]
    Engine(DecisionError),
}

/// Run the engine over `session`. Blocks: call it on a blocking thread.
pub fn run_engine(
    args: EngineArgs,
    session: Box<dyn DecisionModuleSession>,
    hooks: &mut DbHooks,
) -> Result<EngineEnd, EngineError> {
    let EngineArgs {
        spec,
        entities,
        initial,
        current,
        mode,
        candidates,
        keep_detail,
        caps,
        mut sources,
        forecast,
        measures,
        external_coefficients,
        observed,
    } = args;
    let mut initial = codec::initial_state_from_json(&spec, &entities, &initial)
        .map_err(|e| EngineError::Setup(format!("`initialState` answered {e}")))?;
    seed_forecast(&mut initial, forecast);
    let session = RefCell::new(session);
    let mut inputs: BTreeMap<String, Box<dyn InputSource + '_>> = BTreeMap::new();
    for (name, input) in &spec.inputs {
        // A built source wins: a backtest builds every input, `custom` ones too, from its
        // actuals.
        if let Some(built) = sources.remove(name) {
            inputs.insert(name.clone(), built as Box<dyn InputSource>);
            continue;
        }
        if input.source != InputSourceKind::Custom {
            return Err(EngineError::Setup(format!(
                "input `{name}` was not built before the run"
            )));
        }
        let steps = spec.horizon.length;
        // `optimize` re-scores its top on fresh scenarios past the spec's, so the sampler
        // draws those too.
        let drawn = oxy_decision::scenarios_drawn(&spec, matches!(mode, Mode::Optimize));
        let source = SamplerSource::new(&session, name, &entities, (drawn, steps, spec.seed));
        inputs.insert(name.clone(), Box::new(source));
    }
    let mut isolate = IsolateModule::new(&session, Contract::of(&spec));
    // A backtest replays what was actually done where it was recorded; any other run has none.
    let mut module = oxy_decision::observed::ObservedModule::new(&mut isolate, &observed);
    let input = RunInput {
        rows: measures.as_ref().map(|m| m as &dyn RowSinks),
        spec: &spec,
        entities,
        initial,
        inputs,
        module: &mut module as &mut dyn Module,
        external_coefficients,
        current: current.values,
        overrides: current.overrides,
        entity_live: current.entity_live,
        budgets: Budgets {
            max_cells: caps.max_cells,
            max_rows_per_batch: caps.max_rows_per_batch,
        },
        hooks,
    };
    let end = match mode {
        Mode::Evaluate => evaluate(input, &candidates, keep_detail).map(EngineEnd::Evaluated),
        // The report reads each entity's outputs from the raw detail, so a backtest always
        // keeps that; its rows only when asked.
        Mode::Backtest => replay(input, &candidates, keep_detail).map(EngineEnd::Evaluated),
        Mode::Optimize => optimize(input, keep_detail).map(|r| EngineEnd::Optimized(Box::new(r))),
    };
    end.map_err(EngineError::Engine)
}

/// How a run ends, from how the engine ended and what was true when it did.
#[derive(Debug, PartialEq, Eq)]
pub enum Ending {
    /// Every batch ran.
    Done,
    /// Wall time: keep what finished, under this reason.
    Partial(String),
    Cancelled,
    Failed(String),
    /// The test-only fault hook fired: write nothing (ruling R6).
    Crashed,
}

pub const WALL_TIME: &str = "wall_time";
/// Ruling R8: out of wall time before any batch finished.
pub const WALL_TIME_NOTHING: &str = "wall_time: no batch finished";
/// Out of wall time with the module stopped mid-batch (it did not return within the grace).
pub const WALL_TIME_STOPPED: &str = "wall_time: the module was stopped before its batch finished";

/// What the run knew when the engine returned.
#[derive(Clone, Copy, Debug, Default)]
pub struct Circumstances {
    pub cancelled: bool,
    pub past_deadline: bool,
    pub crashed: bool,
}

/// A module error that is the run stopping the isolate, not the module failing: the
/// terminator answers the call in flight `Terminated`, and every later call `Gone`.
fn stopped_by_us(e: &DecisionError) -> bool {
    let stopped = [
        DecisionCallError::Terminated.to_string(),
        DecisionCallError::Gone.to_string(),
    ];
    match e {
        DecisionError::Module(m) => stopped.contains(&m.why),
        DecisionError::ModuleAt { why, .. } => stopped.contains(why),
        _ => false,
    }
}

/// The ending. A stop is read before a failure: a module the run itself stopped (cancel, or
/// wall time plus the grace) ends cancelled or partial, never failed.
pub fn ending(result: &Result<EngineEnd, EngineError>, now: Circumstances) -> Ending {
    if now.crashed {
        return Ending::Crashed;
    }
    match result {
        Ok(end) => finished(end),
        Err(EngineError::Engine(DecisionError::Cancelled { .. })) => Ending::Cancelled,
        Err(EngineError::Engine(e)) if stopped_by_us(e) && now.cancelled => Ending::Cancelled,
        Err(EngineError::Engine(e)) if stopped_by_us(e) && now.past_deadline => {
            Ending::Partial(WALL_TIME_STOPPED.to_string())
        }
        Err(EngineError::Engine(e)) => Ending::Failed(super::run::errors::stored(e)),
        Err(e) => Ending::Failed(e.to_string()),
    }
}

/// The ending of an engine that returned: done, or partial at the stop it read.
fn finished(end: &EngineEnd) -> Ending {
    match end.partial() {
        None => Ending::Done,
        Some(Partial {
            reason: Stop::WallTime,
            batches_done: 0,
        }) => Ending::Partial(WALL_TIME_NOTHING.to_string()),
        Some(Partial {
            reason: Stop::WallTime,
            ..
        }) => Ending::Partial(WALL_TIME.to_string()),
        Some(Partial {
            reason: Stop::Cancelled,
            ..
        }) => Ending::Cancelled,
    }
}

/// The run's `batches_done`: the engine's count when it stopped partial, else the hooks'.
///
/// A run that keeps detail runs its batches without the hooks (ruling R9), so for a done run
/// the plan, when there is one, is the count; `optimize` has none, and its search batches
/// all reach the hooks.
pub fn batches_done(partial: Option<Partial>, planned: Option<i32>, counted: i32) -> i32 {
    match partial {
        Some(p) => p.batches_done as i32,
        None => planned.map_or(counted, |p| p.max(counted)),
    }
}

/// Whether the ending stores what the engine produced (candidates, sensitivity, detail).
pub fn keeps_results(ending: &Ending) -> bool {
    matches!(ending, Ending::Done | Ending::Partial(_))
}

/// Batches `evaluate` will run (`max_rows_per_batch` splitting as the step loop splits them),
/// so progress has a denominator. `optimize`'s depends on the search, so it has none.
pub fn evaluate_batches(entities: usize, scenarios: u32, candidates: usize, cap: usize) -> i32 {
    let per_candidate = (scenarios as usize).saturating_mul(entities);
    if per_candidate == 0 || candidates == 0 {
        return 0;
    }
    let cap = cap.max(1);
    let n = match per_candidate <= cap {
        true => candidates.div_ceil(cap / per_candidate),
        false => candidates * (scenarios as usize).div_ceil((cap / entities).max(1)),
    };
    i32::try_from(n).unwrap_or(i32::MAX)
}
