//! The `*.decision.yml` spec: typed, parsed from YAML, and validated so that
//! every problem is reported at once rather than the first.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer};

#[cfg(test)]
mod tests;
mod validate;
pub use validate::MAX_HORIZON;
pub(crate) use validate::{is_identifier, move_per_entity, parameter as validate_parameter};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionSpec {
    pub name: String,
    /// The decision's TypeScript module, relative to the decision file: what
    /// `oxyc decision publish` bundles into the decision's build.
    pub module: String,
    pub entities: EntitiesSpec,
    pub horizon: Horizon,
    pub scenarios: u32,
    pub seed: u64,
    pub inputs: BTreeMap<String, InputSpec>,
    pub state: BTreeMap<String, StateType>,
    #[serde(default)]
    pub history: Option<HistorySpec>,
    pub policies: Vec<PolicyRef>,
    pub parameters: BTreeMap<String, ParameterSpec>,
    /// Parameters the search must not move: each keeps its bounds for validation but has
    /// one level in the space, the baseline's value (live, else the `default`), pinned in
    /// every candidate for every entity. Filled by `file::resolve` for a parameter the
    /// decision file's `search:` leaves out; an inline spec may set it too.
    #[serde(default)]
    pub held: BTreeSet<String>,
    /// Parameters searched per entity (`per_entity: true`): each entity gets its own value,
    /// its levels built around its own live value, chosen by the contribution search
    /// (`search::per_entity`). Other parameters stay at their live values while these are
    /// searched. A held one is held. Filled from the parameter's `per_entity:` (inline) or
    /// its `search:` entry (decision file).
    #[serde(default)]
    pub per_entity: BTreeSet<String>,
    /// The bounds a live value is checked against, where they differ from `parameters`':
    /// the control schema's, which a `search:` entry narrows `parameters` inside of. A
    /// parameter absent here is checked against its own bounds. Filled by `file::resolve`.
    #[serde(default)]
    pub live_bounds: BTreeMap<String, (f64, f64)>,
    /// Declaration order is application order.
    #[serde(default, deserialize_with = "ordered_edges")]
    pub causal: Vec<(String, CausalEdgeSpec)>,
    pub outputs: Vec<String>,
    #[serde(default)]
    pub business_logic: Option<Vec<String>>,
    pub metrics: BTreeMap<String, MetricSpec>,
    #[serde(default = "default_quantiles")]
    pub quantiles: Vec<f64>,
    pub goal: GoalSpec,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub search: SearchSpec,
    /// What a `backtest` run compares its outputs with **[format]**.
    #[serde(default)]
    pub backtest: Option<BacktestSpec>,
    /// `record_forecasts: true`: an `evaluate` or `optimize` run records its baseline's
    /// `outputs.*` into Airdynamic, as the producer `decision_<name>` (plan 4, Call 64). A
    /// file without the key hashes as before (`spec_hash` hashes the file as authored).
    #[serde(default)]
    pub record_forecasts: bool,
}

/// `backtest:` **[format]**: per output, the measure that holds its actual values, read per
/// entity (`entities.key`) per `horizon.step` bucket of `time_dimension` (a bare name is a
/// member of each measure's own view).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BacktestSpec {
    pub time_dimension: String,
    /// `{ <output>: <view.measure> }`.
    pub compare: BTreeMap<String, String>,
    /// `{ <action>: { measure, when? } }` **[format]**: what was actually done, per entity
    /// per bucket, replayed in place of the policy's action (`crate::observed`).
    #[serde(default)]
    pub observed_actions: BTreeMap<String, ObservedActionSpec>,
    /// `{ <compared output>: <view.measure> }` **[format]**: where the output's actual is a
    /// real reading (the measure above 0), the only buckets the comparison counts.
    #[serde(default)]
    pub observable: BTreeMap<String, String>,
}

/// One observed action: its recorded value (`measure`), and where it is in force (`when`,
/// a measure read as true above 0; absent, wherever `measure` has a row).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedActionSpec {
    pub measure: String,
    #[serde(default)]
    pub when: Option<String>,
}

fn default_quantiles() -> Vec<f64> {
    vec![0.05, 0.5, 0.95]
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntitiesSpec {
    pub topic: String,
    pub key: String,
    #[serde(default)]
    pub filter: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Horizon {
    pub step: StepUnit,
    pub length: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepUnit {
    Hour,
    Day,
    Week,
}

/// serde cannot combine `flatten` with `deny_unknown_fields`, so this one type
/// accepts unknown keys; they land in `params`, which phase 2 reads.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct InputSpec {
    pub source: InputSourceKind,
    #[serde(flatten)]
    pub params: BTreeMap<String, serde_yaml::Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputSourceKind {
    Projection,
    Forecast,
    Empirical,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StateType {
    Int,
    Number,
    Delay,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistorySpec {
    pub length: usize,
    pub series: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyRef {
    pub export: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum ParameterSpec {
    Number {
        min: f64,
        max: f64,
        step: Option<f64>,
        default: f64,
        max_step: Option<f64>,
    },
    Int {
        min: i64,
        max: i64,
        default: i64,
        max_step: Option<i64>,
    },
    Bool {
        default: bool,
    },
    Enum {
        values: Vec<String>,
        default: String,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CausalEdgeSpec {
    pub driver: Option<String>,
    pub action: Option<String>,
    pub affects: String,
    pub form: Option<EdgeForm>,
    /// Scales a `multiply` factor, `1 + c · shape(x / at)`: on an action edge, or on a driver
    /// edge whose `form` is `multiply` (ruling R28). A driver edge of any other form refuses
    /// it, and `at`.
    pub shape: Option<Shape>,
    #[serde(default)]
    pub lag: usize,
    /// Adstock over the action: action edges only.
    pub carryover: Option<usize>,
    pub at: Option<f64>,
    pub source: EdgeSource,
    pub coefficient: Option<RangeSpec>,
    /// `fitted` / `measured`: the semantic measure whose history is what the edge moves
    /// (the `affects` input's series).
    pub measure: Option<String>,
    /// `fitted` / `measured`: the semantic measure whose history is the edge's driver or
    /// action (ad spend per day, unmet units) **[format]**.
    pub driver_measure: Option<String>,
    /// `fitted`: the time dimension both histories are bucketed by, at `horizon.step`. A
    /// bare name is read as a member of each history's own view (`measure`'s for the
    /// target, `driver_measure`'s for the driver), so two views must share the name; qualify
    /// it to read both by one view's dimension **[format]**.
    pub time_dimension: Option<String>,
    /// `fitted`: history steps read, ending at the run's as-of. Default 365 days, 52
    /// weeks or 8 weeks of hours **[format]**.
    pub lookback: Option<usize>,
    /// `fitted`: a segment or boolean dimension of `measure`'s view, true where its reading
    /// is real (in stock); other steps are not fitted on.
    pub fit_only_when: Option<String>,
    /// Read the driver or action summed over the entity's group instead of the entity's own
    /// value (cannibalization: a substitute's ad spend taking this entity's demand).
    pub across: Option<Across>,
}

/// A group aggregate of an edge's signal: per (candidate, scenario) block, the sum over the
/// entities sharing this entity's `group_by` attribute, with or without the entity itself.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Across {
    /// A numeric attribute `initialState` returns per entity; equal values form a group.
    pub group_by: String,
    #[serde(default)]
    pub of: AcrossOf,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AcrossOf {
    /// The group's sum without the entity: a group of one reads 0.
    #[default]
    Others,
    /// The group's sum with the entity: a group of one reads its own value.
    All,
}

impl CausalEdgeSpec {
    /// `add` for a driver edge, `multiply` for an action edge, unless declared.
    pub fn effective_form(&self) -> EdgeForm {
        self.form.unwrap_or(if self.action.is_some() {
            EdgeForm::Multiply
        } else {
            EdgeForm::Add
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeForm {
    Add,
    Multiply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    /// `u`.
    Linear,
    /// `ln(1 + u) / ln 2`: keeps growing, ever more slowly. No ceiling.
    Diminishing,
    /// `2u / (1 + u)`: levels off at 2, half of it reached at `u = 1`. With `form: multiply`
    /// the factor tends to `1 + 2c`, so `c` is the uplift at `at` and `2c` the ceiling.
    Saturating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeSource {
    Assumed,
    Fitted,
    Measured,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum RangeSpec {
    Fixed(f64),
    Range { low: f64, likely: f64, high: f64 },
}

/// `{ sum: "..." }`, `{ count_steps: "..." }` or `{ measure: view.measure }`. serde_yaml
/// reads a map as an enum only through YAML tags, so this goes through a struct of options.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "MetricRaw")]
pub enum MetricSpec {
    Sum(String),
    CountSteps(String),
    /// A semantic measure, evaluated over the simulated rows by the caller's row sink
    /// (`oxy_decision::rows`, in the engine). A run given no sink refuses it, and so does
    /// one with `per_entity` parameters (`oxy_decision::run::prepare`).
    Measure(MeasureMetric),
}

/// `{ measure: view.measure, columns: { <column>: <simulated name> } }`.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasureMetric {
    /// `view.measure` in the workspace's semantic model.
    pub measure: String,
    /// A column the measure reads → the output, state, input, action or attribute that
    /// holds it in the simulation. A column left out is read from the name it has.
    pub columns: BTreeMap<String, String>,
}

impl MetricSpec {
    /// The expression the engine accumulates; `None` for an unresolved measure.
    pub fn expression(&self) -> Option<&str> {
        match self {
            Self::Sum(e) | Self::CountSteps(e) => Some(e),
            Self::Measure(_) => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetricRaw {
    sum: Option<String>,
    count_steps: Option<String>,
    measure: Option<String>,
    columns: Option<BTreeMap<String, String>>,
}

impl TryFrom<MetricRaw> for MetricSpec {
    type Error = String;
    fn try_from(raw: MetricRaw) -> Result<Self, String> {
        if raw.columns.is_some() && raw.measure.is_none() {
            return Err(
                "`columns` maps a `measure`'s columns; this metric has no `measure`".into(),
            );
        }
        match (raw.sum, raw.count_steps, raw.measure) {
            (Some(e), None, None) => Ok(Self::Sum(e)),
            (None, Some(e), None) => Ok(Self::CountSteps(e)),
            (None, None, Some(measure)) => Ok(Self::Measure(MeasureMetric {
                measure,
                columns: raw.columns.unwrap_or_default(),
            })),
            _ => Err("a metric needs exactly one of `sum` / `count_steps` / `measure`".into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoalSpec {
    #[serde(default)]
    pub maximize: Option<String>,
    #[serde(default)]
    pub minimize: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchSpec {
    pub budget: usize,
    pub method: SearchMethod,
    pub top_k: usize,
}

impl Default for SearchSpec {
    fn default() -> Self {
        Self {
            budget: 200,
            method: SearchMethod::Auto,
            top_k: 5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchMethod {
    Auto,
    Grid,
    Halving,
}

/// Every problem found, not the first.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("invalid decision spec: {}", problems.join("; "))]
pub struct SpecError {
    pub problems: Vec<String>,
}

fn ordered_edges<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<(String, CausalEdgeSpec)>, D::Error> {
    let map = serde_yaml::Mapping::deserialize(d)?;
    map.into_iter()
        .map(|(k, v)| {
            let name = k
                .as_str()
                .ok_or_else(|| serde::de::Error::custom("causal edge names must be strings"))?
                .to_string();
            // Named from the document's root, down to the key that failed, so a run's
            // lenient read (`crate::keys`) can find a key this binary does not know.
            let edge = serde_path_to_error::deserialize(v).map_err(|e| {
                let at = match e.path().iter().next() {
                    None => format!("causal.{name}"),
                    Some(_) => format!("causal.{name}.{}", e.path()),
                };
                serde::de::Error::custom(format!("{at}: {}", e.inner()))
            })?;
            Ok((name, edge))
        })
        .collect()
}

/// The semantic checks `parse` runs after deserializing, for a spec built in code: every
/// problem at once.
pub fn validate(spec: &DecisionSpec) -> Result<(), SpecError> {
    let problems = validate::validate(spec);
    match problems.is_empty() {
        true => Ok(()),
        false => Err(SpecError { problems }),
    }
}

/// Parse and validate a `*.decision.yml` document.
pub fn parse(yaml: &str) -> Result<DecisionSpec, SpecError> {
    let fail = |m: String| SpecError { problems: vec![m] };
    let mut value: serde_yaml::Value =
        serde_yaml::from_str(yaml).map_err(|e| fail(e.to_string()))?;
    let mut problems = validate::refuse_deferred(&mut value);
    problems.extend(validate::move_per_entity(&mut value));
    let spec = match serde_yaml::from_value::<DecisionSpec>(value) {
        Ok(spec) => {
            problems.extend(validate::validate(&spec));
            Some(spec)
        }
        Err(e) => {
            problems.push(e.to_string());
            None
        }
    };
    match spec {
        Some(spec) if problems.is_empty() => Ok(spec),
        _ => Err(SpecError { problems }),
    }
}
