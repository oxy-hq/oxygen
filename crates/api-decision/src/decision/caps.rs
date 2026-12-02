//! The limits a decision run runs under (ruling R-a8): the server's caps, lowered by the
//! file's `limits:` and the request's `budgets`, never raised by either. A run over its cell
//! cap is refused before the engine starts, with the numbers; so is one whose detail would
//! outgrow `OXY_DECISION_MAX_DETAIL_VALUES` (review I3).

use oxy_decision::file::Limits;
use oxy_decision::search::ParameterSpace;
use oxy_decision::spec::{EdgeSource, RangeSpec, StateType};
use oxy_decision::{Candidate, DecisionError, DecisionSpec};

use super::payload::{Mode, RequestBudgets};

/// The server's ceilings, from the environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerCaps {
    pub max_cells: u64,
    pub wall_secs: u64,
    pub heap_mb: u32,
    pub max_rows_per_batch: usize,
    /// Read where a run is started (more in flight is refused there), not by the executor.
    pub max_in_flight_per_workspace: u32,
    /// The detail a run may keep before it summarizes it (review I3); server only.
    pub max_detail_values: u64,
}

impl Default for ServerCaps {
    fn default() -> Self {
        Self {
            max_cells: 5_000_000_000,
            wall_secs: 3600,
            heap_mb: 1024,
            max_rows_per_batch: 1_000_000,
            max_in_flight_per_workspace: 4,
            max_detail_values: 5_000_000,
        }
    }
}

impl ServerCaps {
    pub fn from_env() -> Self {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// The caps from `lookup`; an unset or unparseable value keeps its default.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let d = Self::default();
        fn read<T: std::str::FromStr>(v: Option<String>, default: T) -> T {
            v.and_then(|s| s.trim().parse().ok()).unwrap_or(default)
        }
        Self {
            max_cells: read(lookup("OXY_DECISION_MAX_CELLS"), d.max_cells),
            wall_secs: read(lookup("OXY_DECISION_WALL_SECS"), d.wall_secs),
            heap_mb: read(lookup("OXY_DECISION_HEAP_MB"), d.heap_mb),
            max_rows_per_batch: read(
                lookup("OXY_DECISION_MAX_ROWS_PER_BATCH"),
                d.max_rows_per_batch,
            ),
            max_in_flight_per_workspace: read(
                lookup("OXY_DECISION_MAX_IN_FLIGHT_PER_WORKSPACE"),
                d.max_in_flight_per_workspace,
            ),
            max_detail_values: read(
                lookup("OXY_DECISION_MAX_DETAIL_VALUES"),
                d.max_detail_values,
            ),
        }
    }
}

/// The limits one run runs under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub max_cells: u64,
    pub wall_secs: u64,
    pub heap_mb: u32,
    pub max_rows_per_batch: usize,
    pub max_detail_values: u64,
}

fn lowest<T: Ord + Copy>(server: T, others: [Option<T>; 2]) -> T {
    others.into_iter().flatten().fold(server, T::min)
}

/// min(server, file `limits:`, request `budgets`), per limit.
pub fn effective(server: ServerCaps, file: Option<Limits>, req: RequestBudgets) -> Caps {
    let file = file.unwrap_or(Limits {
        max_cells: None,
        wall_seconds: None,
        heap_mb: None,
    });
    Caps {
        max_cells: lowest(server.max_cells, [file.max_cells, req.max_cells]),
        wall_secs: lowest(server.wall_secs, [file.wall_seconds, req.wall_seconds]),
        heap_mb: lowest(server.heap_mb, [file.heap_mb, None]),
        max_rows_per_batch: server.max_rows_per_batch.max(1),
        max_detail_values: server.max_detail_values,
    }
}

/// What a run is about to do, as far as its cell count goes.
#[derive(Clone, Copy, Debug)]
pub struct Work<'a> {
    pub entities: usize,
    pub mode: Mode,
    /// `evaluate`'s given candidates (the baseline is added); ignored for `optimize`.
    pub candidates: usize,
    pub keep_detail: bool,
    /// The live parameters: a live value off the grid is one more level.
    pub current: Option<&'a Candidate>,
}

/// Why a run was refused before anything ran.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Refusal(pub String);

/// The candidates `optimize`'s search scores: `min(budget, space size)`, at least 1.
fn search_size(spec: &DecisionSpec, work: &Work) -> u64 {
    let live = work.current.cloned().unwrap_or_default();
    let space = ParameterSpace::with_held(&spec.parameters, &spec.held, &live);
    let n = space.size().min(spec.search.budget as u128).max(1);
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// Candidate runs on every scenario, counted as the engine's own budget check counts them:
/// `evaluate` the baseline plus the candidates; `optimize` the search's `min(budget, size)`
/// (at least 1), four edge re-runs per ranged `assumed` edge, the baseline and `top_k`
/// re-scored on fresh scenarios for the best-vs-baseline test, and with detail the baseline
/// and `top_k` re-run.
pub fn candidate_runs(spec: &DecisionSpec, work: &Work) -> u64 {
    if work.mode.evaluates() {
        return 1 + work.candidates as u64;
    }
    let search = search_size(spec, work);
    let edges = (spec.causal.iter())
        .filter(|(_, e)| {
            e.source == EdgeSource::Assumed
                && matches!(e.coefficient, Some(RangeSpec::Range { .. }))
        })
        .count() as u64;
    let top = 1 + (spec.search.top_k as u64).min(search);
    let detail = match work.keep_detail {
        true => top,
        false => 0,
    };
    search
        .saturating_add(edges.saturating_mul(4))
        .saturating_add(detail)
        .saturating_add(top)
}

/// Entities × scenarios × steps × candidate runs against `caps.max_cells`; the refusal says
/// each number, in the engine's words (`DecisionError::OverBudget`). Then the detail estimate
/// against `caps.max_detail_values` ([`check_detail`]).
pub fn check(spec: &DecisionSpec, work: &Work, caps: &Caps) -> Result<(), Refusal> {
    check_cells(spec, work, caps)?;
    check_detail(spec, work, caps)
}

fn check_cells(spec: &DecisionSpec, work: &Work, caps: &Caps) -> Result<(), Refusal> {
    let entities = work.entities as u64;
    let scenarios = u64::from(spec.scenarios);
    let steps = u64::try_from(spec.horizon.length).unwrap_or(u64::MAX);
    let candidates = candidate_runs(spec, work);
    let cells = [scenarios, steps, candidates]
        .into_iter()
        .try_fold(entities, u64::checked_mul);
    match cells {
        Some(c) if c <= caps.max_cells => Ok(()),
        _ => Err(Refusal(
            DecisionError::OverBudget {
                entities,
                scenarios,
                steps,
                candidates,
                cells: cells.unwrap_or(u64::MAX),
                max_cells: caps.max_cells,
            }
            .to_string(),
        )),
    }
}

/// Values one row (candidate × scenario × entity) holds per step of raw detail: number/int
/// state twice (before and after the step), the delay lines, inputs, outputs, and one action
/// per policy (a lower bound: a policy may set more).
fn values_per_row_step(spec: &DecisionSpec) -> u64 {
    let delay = (spec.state.values())
        .filter(|ty| **ty == StateType::Delay)
        .count();
    let state = spec.state.len() - delay;
    let n = 2 * state + delay + spec.inputs.len() + spec.outputs.len() + spec.policies.len();
    n as u64
}

/// A run that keeps detail holds every frame of every step of every scenario of the
/// candidates it keeps until it summarizes them across scenarios: refuse one whose kept
/// (optimize `1 + min(top_k, search)`, as the engine bounds it; evaluate `1 + candidates`)
/// × scenarios × entities × steps × values a row-step exceed `caps.max_detail_values`, naming
/// each number and the cap. Saturating throughout: an estimate past `u64::MAX` is refused.
pub fn check_detail(spec: &DecisionSpec, work: &Work, caps: &Caps) -> Result<(), Refusal> {
    if !work.keep_detail {
        return Ok(());
    }
    let kept = match work.mode {
        Mode::Evaluate | Mode::Backtest => (work.candidates as u64).saturating_add(1),
        Mode::Optimize => (spec.search.top_k as u64)
            .min(search_size(spec, work))
            .saturating_add(1),
    };
    let scenarios = u64::from(spec.scenarios);
    let entities = work.entities as u64;
    let steps = u64::try_from(spec.horizon.length).unwrap_or(u64::MAX);
    let fields = values_per_row_step(spec);
    let values = [scenarios, entities, steps, fields]
        .into_iter()
        .fold(kept, u64::saturating_mul);
    if values <= caps.max_detail_values {
        return Ok(());
    }
    // A backtest keeps its detail for the report whatever the request asks.
    let instead = match work.mode {
        Mode::Backtest => {
            "a backtest keeps its detail to compare outputs, so narrow the window or \
             entities, or pass fewer candidates"
        }
        _ => "run without detail, or on fewer entities or scenarios",
    };
    Err(Refusal(format!(
        "detail refused: {kept} candidates kept × {scenarios} scenarios × {entities} entities \
         × {steps} steps × {fields} values a row-step = {values} detail values held before \
         they are summarized, over the cap of {} (OXY_DECISION_MAX_DETAIL_VALUES); {instead}",
        caps.max_detail_values
    )))
}

/// What the engine holds per row of a batch: its frames, the inputs' paths, the search's
/// totals. Measured (`measures/bench.rs`, 2000 entities × 100 scenarios × 56 steps) at
/// 0.7-2.4 KiB a row, highest for a batch of one whole candidate; nearly flat in the run's
/// length. The highest, rounded up.
const ENGINE_ROW_BYTES: u64 = 2560;
/// What the `measure:` sink's DuckDB holds per column of a row-step. Measured at 6-27 B,
/// more for small batches (DuckDB's fixed overhead); past it the sink spills to disk.
const SINK_CELL_BYTES: u64 = 32;

/// Rows per batch that fit `budget` bytes: what a row costs the engine, plus what each of
/// its steps costs the `measure:` sink per column. At least one row.
pub fn rows_for_memory(budget: u64, steps: usize, measure_columns: usize) -> usize {
    let sink = SINK_CELL_BYTES
        .saturating_mul(steps as u64)
        .saturating_mul(measure_columns as u64);
    let per_row = ENGINE_ROW_BYTES.saturating_add(sink);
    usize::try_from(budget / per_row)
        .unwrap_or(usize::MAX)
        .max(1)
}

/// `caps` with `max_rows_per_batch` lowered to what `budget` holds; never raised.
pub fn sized_to_memory(
    mut caps: Caps,
    budget: Option<u64>,
    steps: usize,
    measure_columns: usize,
) -> Caps {
    if let Some(budget) = budget {
        let fits = rows_for_memory(budget, steps, measure_columns);
        caps.max_rows_per_batch = caps.max_rows_per_batch.min(fits);
    }
    caps
}
