//! Platform inputs (`projection`, `forecast`, `empirical`) fetched from the semantic layer
//! once, before the engine runs, and turned into the pure sources `oxy_decision` samples.
//!
//! [`load`] reads series through the workspace's system-mode runner (ruling R-a5, read-only);
//! [`build`] aligns them on one bucket grid per join group (R-b2), masks censored steps
//! (R-b4, ruling B5), fits projections (R-b1) and builds the sources, with what the run
//! should say about them ([`InputNotes`]) and what they were read as of ([`InputsAsOf`]).
//! `custom` inputs keep the module's `sampler` and never reach here.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use oxy_decision::spec::StepUnit;
use oxy_decision::{InputError, InputSource, Rng};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub mod budget;
pub mod build;
pub mod edges;
pub(crate) mod fetch;
pub use fetch::FutureFrom;
mod fit;
pub(crate) mod grid;
mod hourly;
pub mod load;
pub(crate) mod params;
mod regress;
#[cfg(test)]
mod tests;
pub mod view;

/// One [`SeriesReader::series`] read: `measure` per `entity_key` value per `granularity`
/// bucket of `time_dimension`, over `period` (start inclusive, end exclusive), under
/// `filter` (a segment or boolean dimension of the measure's view) when given.
#[derive(Clone, Copy, Debug)]
pub struct SeriesQuery<'a> {
    pub measure: &'a str,
    pub time_dimension: &'a str,
    pub entity_key: &'a str,
    pub granularity: StepUnit,
    pub period: (NaiveDateTime, NaiveDateTime),
    pub filter: Option<&'a str>,
}

/// One measure's buckets per key, read through the semantic layer.
#[async_trait]
pub trait SeriesReader: Send + Sync {
    /// `measure` per `entity_key` value per `granularity` bucket of `time_dimension`, over
    /// `period` (start inclusive, end exclusive), under `filter` (a segment or boolean
    /// dimension of the measure's view) when given. A key with no rows is absent.
    async fn series(
        &self,
        q: SeriesQuery<'_>,
    ) -> Result<BTreeMap<String, Vec<(NaiveDateTime, f64)>>, String>;

    /// Each `entity_key` value's `attribute` (the `group_by` an empirical input pools by),
    /// read over `measure`'s view.
    async fn attribute(
        &self,
        measure: &str,
        entity_key: &str,
        attribute: &str,
    ) -> Result<BTreeMap<String, String>, String>;

    /// The semantic model's `drivers:` entry on `target` from `driver`, as a `measured`
    /// edge reads it: `None` when `target` declares none. Readers without a semantic model
    /// (test fakes) answer that they cannot tell.
    async fn driver_slope(
        &self,
        target: &str,
        driver: &str,
    ) -> Result<Option<DriverSlope>, String> {
        let _ = (target, driver);
        Err("this reader does not read the semantic model's driver edges".into())
    }
}

/// A declared driver edge, as a `measured` causal edge needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct DriverSlope {
    /// `coefficient`, when declared as a single number.
    pub coefficient: Option<f64>,
    /// `true` when the edge is a per-unit slope: `form` absent or `linear`, and no
    /// multi-term `coefficients`.
    pub linear: bool,
    /// `true` when the edge is a lift per unit: `form: log-linear` (`ln y = a + b x`), one
    /// coefficient.
    pub log_linear: bool,
    pub refs: Vec<String>,
}

/// A run's reader, made per workspace.
pub type SeriesReaders = Arc<dyn Fn(Uuid) -> Box<dyn SeriesReader> + Send + Sync>;

/// A built source as the engine takes it.
pub type BuiltSource = Box<dyn InputSource + Send + Sync>;

/// A source that counts the values it drew below zero (they count during
/// materialization, so they are read after the run).
pub trait CountsNegatives: Send + Sync {
    fn negative_draws(&self) -> u64;
}

macro_rules! counts {
    ($($t:ty),*) => {$(
        impl CountsNegatives for $t {
            fn negative_draws(&self) -> u64 {
                <$t>::negative_draws(self)
            }
        }
    )*};
}
counts!(
    oxy_decision::inputs::sources::ProjectionSource,
    oxy_decision::inputs::sources::EmpiricalSource,
    oxy_decision::inputs::sources::ForecastSource
);

/// The engine's handle on a source the notes also hold.
pub(crate) struct Shared<T>(pub Arc<T>);

impl<T: InputSource> InputSource for Shared<T> {
    fn path(
        &self,
        input: &str,
        entity: &str,
        scenario: u32,
        rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        self.0.path(input, entity, scenario, rng, steps)
    }
}

/// What a run says about one platform input.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct InputNote {
    pub source: String,
    /// The join group (its `time_dimension`), when the input draws dates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Sampled on its own: alone in its join group, or noise from a declared spread.
    pub independent: bool,
    /// A `projection` / `empirical` input with no `fit_only_when` (R-b4).
    pub fitted_without_censoring: bool,
    /// A `forecast` input whose error is the declared `spread`, not learned (R-b5).
    pub declared_spread: bool,
    /// Drawn values below zero (before any floor); set once the run has finished, and
    /// `null` when the count is unknown ([`Self::negative_draws_partial`]).
    pub negative_draws: Option<u64>,
    /// This attempt loaded batches an earlier attempt of the run drew (a resume), so it
    /// never saw their draws: the count is unknown, not short (review I2).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub negative_draws_partial: bool,
    /// The join group's history grid, in steps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_steps: Option<usize>,
    /// Of those, the steps no `fit_only_when` of the group masked for any entity (ruling
    /// B5′; a bucket with no row is a 0, not a gap): the dates the bootstrap may draw.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observable_steps: Option<usize>,
    /// A `projection`'s `regressors`: each one's fitted effect (the lift per unit of the
    /// regressor, `0` when it never moved), the mean over the entities.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub regressors: BTreeMap<String, f64>,
}

/// The notes of every platform input, stored in `decision_runs.input_notes`.
#[derive(Default)]
pub struct InputNotes {
    pub inputs: BTreeMap<String, InputNote>,
    /// Per `fitted` / `measured` causal edge, where its coefficient came from
    /// ([`edges::resolve`]). Not in `input_notes`: the run reports it beside each edge in
    /// `edges_used`.
    pub edges: BTreeMap<String, Value>,
    counters: BTreeMap<String, Arc<dyn CountsNegatives>>,
}

impl std::fmt::Debug for InputNotes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputNotes")
            .field("inputs", &self.inputs)
            .finish_non_exhaustive()
    }
}

impl InputNotes {
    pub(crate) fn count(&mut self, input: &str, source: Arc<dyn CountsNegatives>) {
        self.counters.insert(input.to_string(), source);
    }

    /// Read each source's negative draws into its note. Call after the engine finished;
    /// `resumed` when it loaded batches an earlier attempt drew, whose draws it never saw.
    pub fn settle(&mut self, resumed: bool) {
        for (input, counter) in &self.counters {
            if let Some(note) = self.inputs.get_mut(input) {
                note.negative_draws = (!resumed).then(|| counter.negative_draws());
                note.negative_draws_partial = resumed;
            }
        }
    }

    /// `decision_runs.input_notes` after the engine: settled, `None` with no platform input.
    pub fn into_column(mut self, resumed: bool) -> Option<Value> {
        if self.inputs.is_empty() {
            return None;
        }
        self.settle(resumed);
        Some(self.to_json())
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(&self.inputs).unwrap_or(Value::Null)
    }
}

/// When one input was read, and the latest bucket it returned.
#[derive(Debug, Clone, PartialEq)]
pub struct InputAsOf {
    pub queried_at: DateTime<Utc>,
    pub latest_bucket: Option<NaiveDateTime>,
}

/// Per platform input, what it was read as of (design §4.8).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InputsAsOf(pub BTreeMap<String, InputAsOf>);

impl InputsAsOf {
    /// Add these to a run's `inputs_as_of` object as flat string keys
    /// (`inputs.<name>.queried_at`, `inputs.<name>.latest_bucket`), so the column stays a
    /// map of names to times next to the loaders' entries.
    pub fn merge_into(&self, inputs_as_of: &mut Value) {
        if !inputs_as_of.is_object() {
            *inputs_as_of = json!({});
        }
        let Some(map) = inputs_as_of.as_object_mut() else {
            return;
        };
        for (name, at) in &self.0 {
            map.insert(
                format!("inputs.{name}.queried_at"),
                json!(at.queried_at.to_rfc3339()),
            );
            if let Some(bucket) = at.latest_bucket {
                map.insert(
                    format!("inputs.{name}.latest_bucket"),
                    json!(bucket.format("%Y-%m-%dT%H:%M:%S").to_string()),
                );
            }
        }
    }
}

/// What [`build::sources`] hands the run.
///
/// The fourth part is the forecast view every policy sees, frozen at t0 ([`view`]).
pub type Built = (
    BTreeMap<String, BuiltSource>,
    InputNotes,
    InputsAsOf,
    Option<oxy_decision::Forecast>,
);
