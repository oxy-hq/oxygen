//! Metric accumulation, scenario totals and summaries.

use std::collections::{BTreeMap, BTreeSet};

use crate::DecisionError;
use crate::expr::{CallSet, Compiled, Path, compile, parse};
use crate::frame::{BatchShape, Frame};
use crate::spec::{DecisionSpec, MetricSpec, SpecError};

#[cfg(test)]
mod tests;

/// Where a metric expression's name is read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Outputs,
    State,
    Actions,
    Inputs,
    Attributes,
    Parameters,
    Causal,
}

#[derive(Clone, Debug)]
enum Kind {
    /// Adds the value on every row, every step.
    Sum,
    /// Adds 1 where the value is not 0.
    CountSteps,
}

/// The spec's metrics, compiled. Every slot indexes `sources`.
#[derive(Clone, Debug, Default)]
pub struct CompiledMetrics {
    metrics: Vec<(String, Kind, Compiled)>,
    sources: Vec<(Scope, String)>,
    /// `(metric, action field)` for every action a metric reads.
    action_reads: Vec<(String, String)>,
}

/// A metric that came out non-finite on one row, or whose scenario total did on adding it.
#[derive(Clone, Debug, PartialEq)]
pub struct NonFiniteMetric {
    pub metric: String,
    pub row: usize,
}

/// Why a step's values could not be accumulated.
#[derive(Clone, Debug, PartialEq)]
pub enum MetricError {
    NonFinite(NonFiniteMetric),
    /// `metric` reads action field `action`, which no policy set this step. Reading it as 0
    /// would report a number the run never produced.
    MissingAction {
        metric: String,
        action: String,
    },
}

/// The names each scope offers.
struct Names<'a> {
    spec: &'a DecisionSpec,
    actions: &'a BTreeSet<String>,
    attributes: &'a [String],
}

impl Names<'_> {
    fn has(&self, scope: Scope, n: &str) -> bool {
        let spec = self.spec;
        match scope {
            Scope::Outputs => spec.outputs.iter().any(|o| o == n),
            Scope::State => spec.state.contains_key(n),
            Scope::Actions => self.actions.contains(n),
            Scope::Inputs => spec.inputs.contains_key(n),
            Scope::Attributes => self.attributes.iter().any(|a| a == n),
            Scope::Parameters => spec.parameters.contains_key(n),
            Scope::Causal => spec.causal.iter().any(|(c, _)| c == n),
        }
    }

    /// The scope a path names, or why it names none.
    fn scope_of(&self, p: &Path) -> Result<Scope, String> {
        const BARE: [Scope; 6] = [
            Scope::Outputs,
            Scope::State,
            Scope::Inputs,
            Scope::Attributes,
            Scope::Parameters,
            Scope::Actions,
        ];
        let unknown = |what: String| format!("unknown name `{what}`");
        let n = p.name.as_str();
        let scope = match p.scope.as_deref() {
            None => {
                return BARE
                    .into_iter()
                    .find(|&s| self.has(s, n))
                    .ok_or_else(|| unknown(n.to_string()));
            }
            Some("outputs") => Scope::Outputs,
            Some("state") => Scope::State,
            Some("action") => Scope::Actions,
            Some("inputs") => Scope::Inputs,
            Some("attributes") => Scope::Attributes,
            Some("parameters") => Scope::Parameters,
            Some("causal") => Scope::Causal,
            Some(sc) => {
                return Err(format!(
                    "unknown name `{sc}.{n}`; scopes are action, outputs, state, inputs, \
                     attributes, parameters, causal"
                ));
            }
        };
        match self.has(scope, n) {
            true => Ok(scope),
            false => Err(unknown(format!("{}.{n}", p.scope.as_deref().unwrap_or("")))),
        }
    }
}

impl CompiledMetrics {
    /// No metrics: [`CompiledMetrics::accumulate`] adds nothing.
    pub fn none() -> Self {
        Self::default()
    }

    /// Compile every metric of `spec`; `action_fields` are the names the policies set.
    /// Attribute names are not in the spec; see [`CompiledMetrics::compile_with`].
    pub fn compile(
        spec: &DecisionSpec,
        action_fields: &BTreeSet<String>,
    ) -> Result<Self, SpecError> {
        Self::compile_with(spec, action_fields, &[])
    }

    /// [`CompiledMetrics::compile`], also allowing the named entity `attributes`.
    pub fn compile_with(
        spec: &DecisionSpec,
        action_fields: &BTreeSet<String>,
        attributes: &[String],
    ) -> Result<Self, SpecError> {
        let names = Names {
            spec,
            actions: action_fields,
            attributes,
        };
        let (mut out, mut problems) = (Self::none(), Vec::new());
        for (name, m) in &spec.metrics {
            let (kind, text) = match m {
                MetricSpec::Sum(e) => (Kind::Sum, e),
                MetricSpec::CountSteps(e) => (Kind::CountSteps, e),
                // Evaluated by the run's row sink, not accumulated here (`crate::rows`).
                MetricSpec::Measure(_) => continue,
            };
            match out.metric(&names, text) {
                Ok((c, actions)) => {
                    out.metrics.push((name.clone(), kind, c));
                    (out.action_reads).extend(actions.into_iter().map(|a| (name.clone(), a)));
                }
                Err(why) => problems.push(format!("metrics.{name}: {why}")),
            }
        }
        match problems.is_empty() {
            true => Ok(out),
            false => Err(SpecError { problems }),
        }
    }

    /// The compiled expression and the action fields it reads.
    fn metric(
        &mut self,
        names: &Names<'_>,
        text: &str,
    ) -> Result<(Compiled, BTreeSet<String>), String> {
        let expr = parse(text).map_err(|e| e.to_string())?;
        let (mut why, mut actions) = (None, BTreeSet::new());
        let mut resolve = |p: &Path| match names.scope_of(p) {
            Ok(scope) => {
                if scope == Scope::Actions {
                    actions.insert(p.name.clone());
                }
                Some(self.slot(scope, &p.name))
            }
            Err(w) => {
                why.get_or_insert(w);
                None
            }
        };
        let compiled = compile(&expr, CallSet::Arith, &mut resolve);
        let compiled = compiled.map_err(|e| why.unwrap_or_else(|| e.to_string()))?;
        Ok((compiled, actions))
    }

    fn slot(&mut self, scope: Scope, name: &str) -> usize {
        let key = (scope, name.to_string());
        self.sources
            .iter()
            .position(|s| *s == key)
            .unwrap_or_else(|| {
                self.sources.push(key);
                self.sources.len() - 1
            })
    }

    /// A zeroed [`MetricBuffer`] for a batch of `shape`.
    pub fn buffer(&self, shape: BatchShape) -> MetricBuffer {
        MetricBuffer {
            shape,
            metrics: self.metrics.len(),
            sums: vec![0.0; shape.candidates * shape.scenarios * self.metrics.len()],
            used: false,
            per_entity: false,
        }
    }

    /// As [`Self::buffer`], keeping each entity's sums apart, for a per-entity search's
    /// contributions ([`Self::fold_entities`]); [`Self::fold_into`] still gives the totals.
    pub fn buffer_per_entity(&self, shape: BatchShape) -> MetricBuffer {
        MetricBuffer {
            sums: vec![0.0; shape.rows() * self.metrics.len()],
            per_entity: true,
            ..self.buffer(shape)
        }
    }

    /// Add one step's values into `buf`, over every row; a value or a running total
    /// that is not finite is [`MetricError::NonFinite`]. An action a metric reads that
    /// no policy set this step is [`MetricError::MissingAction`], checked before anything
    /// is added; any other column a source names but the frame lacks reads as 0.
    pub fn accumulate(
        &self,
        step: &MetricStep<'_>,
        buf: &mut MetricBuffer,
    ) -> Result<(), MetricError> {
        let unset = (self.action_reads.iter()).find(|(_, a)| step.actions.get(a).is_none());
        if let Some((metric, action)) = unset {
            return Err(MetricError::MissingAction {
                metric: metric.clone(),
                action: action.clone(),
            });
        }
        let rows = step.shape.rows();
        buf.used |= rows > 0;
        let column = |(scope, n): &(Scope, String)| step.frame(*scope).get(n);
        let zeros = match self.sources.iter().all(|s| column(s).is_some()) {
            true => Vec::new(),
            false => vec![0.0; rows],
        };
        let cols: Vec<&[f64]> = (self.sources.iter())
            .map(|s| column(s).unwrap_or(&zeros))
            .collect();
        let entities = step.shape.entities;
        for (m, (name, kind, expr)) in self.metrics.iter().enumerate() {
            let values = expr.eval_columns(&cols, rows);
            add_metric(buf, (m, entities), kind, &values).map_err(|row| non_finite(name, row))?;
        }
        Ok(())
    }

    /// Fold a batch's buffer into `totals`; `scenarios` is the scenario id per scenario index.
    pub fn fold_into(&self, buf: &MetricBuffer, scenarios: &[u32], totals: &mut ScenarioTotals) {
        if !buf.used {
            return;
        }
        let per_cell = if buf.per_entity {
            buf.shape.entities
        } else {
            1
        };
        for (cell, sums) in buf.sums.chunks_exact(buf.metrics.max(1)).enumerate() {
            let cell = cell / per_cell;
            let (c, s) = (cell / buf.shape.scenarios, cell % buf.shape.scenarios);
            let out = (totals.0.entry(c).or_default())
                .entry(scenarios[s])
                .or_default();
            for ((name, _, _), &v) in self.metrics.iter().zip(sums) {
                *out.entry(name.clone()).or_insert(0.0) += v;
            }
        }
    }

    /// A per-entity buffer's sums as `[candidate][entity]` → scenario id → metric; empty
    /// for a buffer that kept none.
    pub fn fold_entities(&self, buf: &MetricBuffer, scenarios: &[u32]) -> EntityTotals {
        if !buf.per_entity {
            return Vec::new();
        }
        let shape = buf.shape;
        let mut out: EntityTotals = vec![vec![Totals::new(); shape.entities]; shape.candidates];
        for (row, sums) in buf.sums.chunks_exact(buf.metrics.max(1)).enumerate() {
            let (c, s, e) = shape.parts(row);
            let cell = out[c][e].entry(scenarios[s]).or_default();
            for ((name, _, _), &v) in self.metrics.iter().zip(sums) {
                cell.insert(name.clone(), v);
            }
        }
        out
    }
}

/// Scenario id → metric → total: one candidate's over entities and steps, or one entity's
/// over steps.
pub type Totals = BTreeMap<u32, BTreeMap<String, f64>>;

/// Per candidate, per entity: that entity's totals.
pub type EntityTotals = Vec<Vec<Totals>>;

fn non_finite(metric: &str, row: usize) -> MetricError {
    MetricError::NonFinite(NonFiniteMetric {
        metric: metric.to_string(),
        row,
    })
}

/// A batch's running metric totals, dense: `(candidate × scenarios + scenario index) ×
/// metrics + metric`. Owned by the batch; folded into [`ScenarioTotals`] once at the end.
#[derive(Clone, Debug)]
pub struct MetricBuffer {
    shape: BatchShape,
    metrics: usize,
    sums: Vec<f64>,
    used: bool,
    /// Sums per row (entity), not per (candidate, scenario).
    per_entity: bool,
}

/// One step's columns over every row of a batch, as metric expressions may read them.
pub struct MetricStep<'a> {
    pub t: usize,
    pub shape: BatchShape,
    /// Scenario id per scenario index of the batch.
    pub scenarios: &'a [u32],
    pub outputs: &'a Frame,
    /// State after the business logic (delay lines as their pending totals).
    pub state: &'a Frame,
    pub actions: &'a Frame,
    /// Inputs after the causal adjustment.
    pub inputs: &'a Frame,
    pub attributes: &'a Frame,
    pub parameters: &'a Frame,
    pub causal: &'a Frame,
}

impl MetricStep<'_> {
    fn frame(&self, scope: Scope) -> &Frame {
        match scope {
            Scope::Outputs => self.outputs,
            Scope::State => self.state,
            Scope::Actions => self.actions,
            Scope::Inputs => self.inputs,
            Scope::Attributes => self.attributes,
            Scope::Parameters => self.parameters,
            Scope::Causal => self.causal,
        }
    }
}

/// Per candidate, per scenario index, per metric: the total over entities and steps.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct ScenarioTotals(pub BTreeMap<usize, Totals>);

impl ScenarioTotals {
    /// Every `(candidate, scenario)` of a batch keyed, with no metric yet.
    pub fn keyed(candidates: usize, scenarios: &[u32]) -> Self {
        Self(
            (0..candidates)
                .map(|c| (c, scenarios.iter().map(|&s| (s, BTreeMap::new())).collect()))
                .collect(),
        )
    }
}

/// Type-7 quantile (linear interpolation) of an ascending slice; `None` when empty or
/// when `q` is not a number. `q` is clamped to `[0, 1]`.
pub fn quantile(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() || q.is_nan() {
        return None;
    }
    let h = (sorted.len() - 1) as f64 * q.clamp(0.0, 1.0);
    let lower = h.floor() as usize;
    let upper = (lower + 1).min(sorted.len() - 1);
    Some(sorted[lower] + (h - lower as f64) * (sorted[upper] - sorted[lower]))
}

pub(crate) use oxy_decision_wire::limits::quantile_key;

/// One metric across scenarios.
#[derive(Clone, Debug, PartialEq)]
pub struct MetricSummary {
    pub mean: Option<f64>,
    /// Keyed `p` + `round(q × 100)`: `0.05` is `"p5"`.
    pub quantiles: BTreeMap<String, Option<f64>>,
}

/// Per metric, the mean and the `quantiles` of its total over `per_scenario`. A mean or
/// quantile that overflows is [`DecisionError::NonFiniteSummary`] (naming candidate 0: the
/// caller knows which candidate this is and says so).
pub fn summarize(
    per_scenario: &Totals,
    quantiles: &[f64],
) -> Result<BTreeMap<String, MetricSummary>, DecisionError> {
    let mut by_metric: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for totals in per_scenario.values() {
        for (name, &v) in totals {
            by_metric.entry(name).or_default().push(v);
        }
    }
    let refuse = |metric: &str, what| DecisionError::NonFiniteSummary {
        metric: metric.to_string(),
        candidate: 0,
        what,
    };
    let mut out = BTreeMap::new();
    for (name, mut xs) in by_metric {
        xs.sort_by(f64::total_cmp);
        let sum = xs.iter().sum::<f64>();
        if !sum.is_finite() {
            return Err(refuse(name, "mean"));
        }
        let mean = (!xs.is_empty()).then(|| sum / xs.len() as f64);
        let mut keyed = BTreeMap::new();
        for &q in quantiles {
            let v = quantile(&xs, q);
            if v.is_some_and(|v| !v.is_finite()) {
                return Err(refuse(name, "quantile"));
            }
            keyed.insert(quantile_key(q), v);
        }
        let quantiles = keyed;
        out.insert(name.to_string(), MetricSummary { mean, quantiles });
    }
    Ok(out)
}

/// Add metric `m`'s values for one step into `buf`, each row into its cell (its entity's,
/// or its scenario's: `rows / entities`). `Err(row)` names the row whose value, or whose
/// running total, is not finite: finite values can still sum past `f64::MAX`.
fn add_metric(
    buf: &mut MetricBuffer,
    (m, entities): (usize, usize),
    kind: &Kind,
    values: &[f64],
) -> Result<(), usize> {
    for (row, &v) in values.iter().enumerate() {
        if !v.is_finite() {
            return Err(row);
        }
        let add = match kind {
            Kind::Sum => v,
            Kind::CountSteps => f64::from(u8::from(v != 0.0)),
        };
        let cell = if buf.per_entity { row } else { row / entities };
        let total = &mut buf.sums[cell * buf.metrics + m];
        *total += add;
        if !total.is_finite() {
            return Err(row);
        }
    }
    Ok(())
}
