//! `backtest` (ruling R-b6, design §4.7): replay a past window on actual inputs as one
//! scenario, and report the simulated outputs against their actual measures.
//!
//! - **Inputs** are every input's `measure` over the window ([`actuals`]), handed to the
//!   engine as fixed paths, the same in every scenario, and the run's `scenarios` is forced
//!   to 1 and its horizon to the window's buckets ([`replay_spec`]).
//! - **Loaders** are asked as of the window's start: `initialState(ctx, entities, { asOf })`
//!   and `currentParameters(ctx, { asOf })` ([`Plan::loader_opts`]). A module that ignores
//!   the argument reads today's, and the run cannot tell.
//! - **Parameters** are the request's `parameters` when given (over `currentParameters`'
//!   values, its overrides kept), else `currentParameters`' ([`then_live`]): the baseline.
//! - **Policies** see the platform inputs' forecast as of the window's start, fitted on the
//!   history before it, as a run started then would have ([`view_spec`]); never the
//!   actuals they are replayed on. A `forecast` input's `measure` over the window is the
//!   realized actual, so its view is its past forecasts (`error_measure`), or, with none, it
//!   is left out of the view and the report names it (ruling B10).
//! - **The window** is at most `horizon.length` buckets (ruling B11): a live run never plans
//!   further, and the view is sized by it.
//! - **Entity churn** (ruling B14): an entity that is new, under the fit floor before the
//!   window, or has no actuals in it is skipped and listed in the report's `skipped`, not
//!   refused ([`churn`]); the rest are replayed. None left is refused.
//! - **Counterfactual replay** is a backtest with `candidates`: each is simulated on the same
//!   actuals and paired against the then-live run ([`compare`]).
//!
//! The engine is `evaluate`'s, with detail kept: the outputs per entity come from it.

use chrono::NaiveDateTime;
use oxy_decision::spec::{InputSourceKind, StepUnit};
use oxy_decision::{DecisionError, DecisionSpec, FixedPaths, Forecast};
use oxy_decision_wire::window::DecisionWindow;
use serde_json::{Map, Value, json};

use super::codec::{CurrentParameters, encode_candidate};
use super::inputs::fetch::{self, Fetched};
use super::inputs::grid::{self, Grid};
use super::inputs::params::refuse;
use super::inputs::{Built, BuiltSource, FutureFrom, InputNotes, InputsAsOf, SeriesReader, build};

pub mod actuals;
pub mod churn;
#[cfg(test)]
mod churn_tests;
pub mod compare;
pub mod request;
#[cfg(test)]
mod tests;

pub use actuals::Actuals;
pub use churn::Skipped;

/// What a backtest read before the module opens, and what its report needs.
#[derive(Debug, Clone)]
pub struct Plan {
    /// As the request gave it.
    pub window: DecisionWindow,
    /// The window's buckets: the replay's steps.
    pub grid: Grid,
    pub actuals: Actuals,
    /// The entities replayed, in the engine's row order: the run's, less `skipped`.
    pub entities: Vec<String>,
    /// The run's entities left out, and why (ruling B14).
    pub skipped: Vec<Skipped>,
    /// `forecast` inputs with no past forecasts, left out of the policies' view (B10).
    pub forecast_view_omitted: Vec<String>,
}

/// The buckets of `unit` from the one holding `start` up to `end` (exclusive; a bucket
/// `end` falls inside is the window's last).
pub fn window_grid(unit: StepUnit, (start, end): (NaiveDateTime, NaiveDateTime)) -> Grid {
    let first = grid::floor(unit, start);
    let step = grid::step(unit).num_seconds();
    let span = (end - first).num_seconds().max(1);
    let len = usize::try_from((span + step - 1) / step).unwrap_or(usize::MAX);
    Grid {
        unit,
        start: first,
        len,
    }
}

/// The spec the replay runs: one scenario, a horizon of the window's buckets.
pub fn replay_spec(spec: &DecisionSpec, steps: usize) -> DecisionSpec {
    let mut s = spec.clone();
    s.scenarios = 1;
    s.horizon.length = steps;
    s
}

/// Read the window's actuals and the as-of-start forecast view, set aside the entities they
/// cannot replay ([`churn`]), and turn `spec` into the replay's: the run's platform inputs
/// are the kept entities' actuals, with no notes (nothing is sampled).
pub async fn prepare(
    reader: &dyn SeriesReader,
    spec: &mut DecisionSpec,
    entities: &[String],
    window: &DecisionWindow,
) -> Result<(Built, Plan), DecisionError> {
    let grid = request::window_buckets(spec, window).map_err(|e| refuse("", "", e))?;
    let mut actuals = actuals::read(reader, spec, entities, &grid).await?;
    let (view, forecast_view_omitted) = view_spec(spec, &grid);
    let at = (grid.start, FutureFrom::PastForecasts);
    let fetched = match &view {
        Some(v) => fetch::all(v, reader, at).await?,
        None => Default::default(),
    };
    let young = churn::young(&fetched, entities);
    let (kept, skipped) = churn::keep(entities, young, std::mem::take(&mut actuals.missing))?;
    actuals.retain(&kept);
    let forecast = match view {
        Some(v) => assemble_view(v, &kept, fetched).await?,
        None => None,
    };
    *spec = replay_spec(spec, grid.len);
    let built = (
        fixed_sources(&actuals),
        InputNotes::default(),
        InputsAsOf::default(),
        forecast,
    );
    let plan = Plan {
        window: window.clone(),
        grid,
        actuals,
        entities: kept,
        skipped,
        forecast_view_omitted,
    };
    Ok((built, plan))
}

/// Each input's actual paths, the same in every scenario.
fn fixed_sources(actuals: &Actuals) -> std::collections::BTreeMap<String, BuiltSource> {
    (actuals.inputs.iter())
        .map(|(input, paths)| {
            let keyed = (paths.iter())
                .map(|(e, path)| ((input.clone(), e.clone()), path.clone()))
                .collect();
            (input.clone(), Box::new(FixedPaths(keyed)) as BuiltSource)
        })
        .collect()
}

/// The spec of the forecast the policies would have seen from the window's start: the
/// platform inputs over the window's buckets (`spec`'s own scenarios for its bands). `None`
/// when no platform input is left. Also the `forecast` inputs left out for having no past
/// forecasts (ruling B10).
pub fn view_spec(spec: &DecisionSpec, grid: &Grid) -> (Option<DecisionSpec>, Vec<String>) {
    let mut view = spec.clone();
    view.horizon.length = grid.len;
    let omitted: Vec<String> = (spec.inputs.iter())
        .filter(|(_, i)| {
            i.source == InputSourceKind::Forecast && !i.params.contains_key("error_measure")
        })
        .map(|(name, _)| name.clone())
        .collect();
    view.inputs.retain(|name, _| !omitted.contains(name));
    let any = (view.inputs.values()).any(|i| i.source != InputSourceKind::Custom);
    (any.then_some(view), omitted)
}

/// The view, fitted on the history before the window over the kept entities, a `forecast`
/// input's point from its past forecasts.
async fn assemble_view(
    view: DecisionSpec,
    entities: &[String],
    fetched: std::collections::BTreeMap<String, Fetched>,
) -> Result<Option<Forecast>, DecisionError> {
    let entities = entities.to_vec();
    tokio::task::spawn_blocking(move || build::assemble(&view, &entities, fetched))
        .await
        .map_err(|e| refuse("", "", format!("fitting the inputs panicked: {e}")))?
        .map(|built| built.3)
}

/// `request` parameters over `current`'s values (overrides kept); `current` as read
/// without them.
pub fn then_live(
    spec: &DecisionSpec,
    mut current: CurrentParameters,
    request: Option<&Map<String, Value>>,
) -> Result<CurrentParameters, String> {
    let Some(request) = request else {
        return Ok(current);
    };
    let given = encode_candidate(spec, request).map_err(|e| format!("`parameters`: {e}"))?;
    current.values.get_or_insert_default().extend(given);
    Ok(current)
}

impl Plan {
    /// The window's first bucket, as the loaders' `asOf` (ISO 8601, UTC).
    pub fn as_of(&self) -> String {
        self.grid.start.format("%Y-%m-%dT%H:%M:%SZ").to_string()
    }

    /// The loaders' extra argument.
    pub fn loader_opts(&self) -> Value {
        json!({ "asOf": self.as_of() })
    }

    /// What the report says of the window.
    pub fn window_json(&self) -> Value {
        json!({
            "start": self.window.start,
            "end": self.window.end,
            "as_of": self.as_of(),
            "step": format!("{:?}", self.grid.unit).to_lowercase(),
            "steps": self.grid.len,
        })
    }

    /// The run's `inputs_as_of` gains the as-of the loaders and the forecast view were
    /// read at.
    pub fn merge_as_of(&self, inputs_as_of: &mut Value) {
        if let Some(map) = inputs_as_of.as_object_mut() {
            map.insert("backtest.as_of".into(), json!(self.as_of()));
        }
    }
}
