//! What a run's platform inputs cost, refused against `max_cells` before any series is read
//! or fitted (review I6). Two parts, in cells:
//!
//! - **the frozen view** ([`super::view`]) samples `scenarios` paths of `steps` per entity
//!   for every `projection` / `forecast` input, up front: entities × scenarios × steps × those
//!   inputs;
//! - **the reads**: per entity, every bucket the fetch asks for. An input that draws dates
//!   reads its join group's history grid for its `measure`, and again for `fit_only_when`
//!   and for `error_measure`; a `forecast` reads its future over `steps`; a backtest reads
//!   every input's and compared output's actuals over the window.
//!
//! - **a fitted causal edge's reads**: its `lookback` grid, for `measure`, `driver_measure`
//!   and again for `fit_only_when` ([`super::edges`]).
//!
//! A backtest's view is sampled at the file's `scenarios` over the window (rulings B10, B11),
//! without the `forecast` inputs B10 leaves out; its replay (one scenario) is the engine's
//! work, which `caps::check` counts.

use std::collections::BTreeMap;

use oxy_decision::DecisionSpec;
use oxy_decision::spec::{EdgeSource, InputSourceKind};

use super::super::caps::Refusal;
use super::edges::default_lookback;
use super::fetch::{group_lookbacks, platform};
use super::params::Params;

struct Work {
    entities: u64,
    scenarios: u64,
    steps: u64,
    view: u64,
    buckets: u64,
}

impl Work {
    fn cells(&self) -> Option<u64> {
        let view = [self.scenarios, self.steps, self.view]
            .into_iter()
            .try_fold(self.entities, u64::checked_mul)?;
        view.checked_add(self.entities.checked_mul(self.buckets)?)
    }
}

/// `spec`'s platform-input work over `entities` against `max_cells`; `window` is a
/// backtest's, in steps. The refusal names every number.
pub fn check(
    spec: &DecisionSpec,
    entities: usize,
    window: Option<usize>,
    max_cells: u64,
) -> Result<(), Refusal> {
    let w = work(spec, entities, window)?;
    let cells = w.cells();
    match cells {
        Some(c) if c <= max_cells => Ok(()),
        _ => Err(Refusal(format!(
            "run refused before reading its inputs: {e} entities × {} scenarios × {} steps × \
             {} projection or forecast inputs (the forecast view) + {e} entities × {} buckets \
             read = {} cells, over the budget of {max_cells}",
            w.scenarios,
            w.steps,
            w.view,
            w.buckets,
            cells.unwrap_or(u64::MAX),
            e = w.entities,
        ))),
    }
}

fn work(spec: &DecisionSpec, entities: usize, window: Option<usize>) -> Result<Work, Refusal> {
    let steps = window.unwrap_or(spec.horizon.length);
    let mut inputs = platform(spec).map_err(|e| Refusal(e.to_string()))?;
    let mut actuals = 0usize;
    if window.is_some() {
        // B10: a forecast with no past forecasts is out of a backtest's view.
        inputs.retain(|_, p| p.kind != InputSourceKind::Forecast || p.error_measure.is_some());
        let compared = (spec.backtest.as_ref()).map_or(0, |b| b.compare.len());
        actuals = (spec.inputs.len() + compared).saturating_mul(steps);
    }
    let view = (inputs.values())
        .filter(|p| {
            matches!(
                p.kind,
                InputSourceKind::Projection | InputSourceKind::Forecast
            )
        })
        .count();
    let grids = group_lookbacks(&inputs, spec.horizon.step, steps);
    let buckets = (inputs.values())
        .map(|p| buckets_read(p, &grids, steps))
        .fold(actuals, usize::saturating_add)
        .saturating_add(edge_buckets(spec));
    let wide = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    Ok(Work {
        entities: wide(entities),
        scenarios: u64::from(spec.scenarios),
        steps: wide(steps),
        view: wide(view),
        buckets: wide(buckets),
    })
}

/// The buckets every `fitted` edge reads per entity ([`super::edges`]).
fn edge_buckets(spec: &DecisionSpec) -> usize {
    (spec.causal.iter())
        .filter(|(_, e)| e.source == EdgeSource::Fitted)
        .map(|(_, e)| {
            let grid = e
                .lookback
                .unwrap_or_else(|| default_lookback(spec.horizon.step));
            grid.saturating_mul(2 + usize::from(e.fit_only_when.is_some()))
        })
        .fold(0, usize::saturating_add)
}

/// The buckets one input's fetch reads per entity ([`super::fetch::input`]).
fn buckets_read(p: &Params, grids: &BTreeMap<String, usize>, steps: usize) -> usize {
    let history = match p.draws_dates() {
        true => grids.get(&p.time_dimension).copied().unwrap_or(0),
        false => 0,
    };
    let reads = 1 + usize::from(p.fit_only_when.is_some()) + usize::from(p.error_measure.is_some());
    let future = match p.kind {
        InputSourceKind::Forecast => steps,
        _ => 0,
    };
    // Each regressor reads the history grid and the horizon.
    let regressors = p
        .regressors
        .len()
        .saturating_mul(history.saturating_add(steps));
    (history.saturating_mul(reads).saturating_add(future)).saturating_add(regressors)
}
