//! The coefficients of `fitted` and `measured` causal edges, resolved before the module
//! opens (design §4.4b). An `assumed` edge carries its own range and is not read here.
//!
//! - **`fitted`**: `driver_measure` and `measure` are read per entity over `lookback` steps
//!   of `horizon.step` ending at the run's as-of, through the same reader as the platform
//!   inputs (system mode, read-only), and fitted in the edge's own form
//!   ([`oxy_decision::causal::fit`]). `fit_only_when` masks the steps whose `measure`
//!   reading is not real (out of stock). A bucket with no row is 0, as for inputs (ruling
//!   B5′). The run samples the fit's triangular range.
//! - **`measured`**: the slope an experiment wrote onto the semantic model's driver edge
//!   `driver_measure → measure` (`internal-docs/experiments.md`, "Write back"). It must be
//!   a single linear `coefficient` carrying an `experiment:` ref; a declared number with no
//!   such ref was not measured, and is refused rather than read as if it were. The run
//!   samples it as a fixed value: the experiment's interval is not on the edge.
//!
//! A refusal fails the run up front naming the edge, never a silent 0. A backtest fits as
//! of its window's start, so the replay leans on nothing the window itself taught.

use crate::decision::inputs::SeriesQuery;
use std::collections::BTreeMap;

use chrono::NaiveDateTime;
use oxy_decision::causal::CoefficientRange;
use oxy_decision::causal::fit::{EdgeHistory, FittedEdge, fit_edge};
use oxy_decision::spec::{CausalEdgeSpec, EdgeForm, EdgeSource, StepUnit};
use oxy_decision::{DecisionError, DecisionSpec};
use serde_json::{Value, json};

use super::SeriesReader;
use super::grid::Grid;
use super::params::{read_failed, refuse};

/// What the edges resolved to: the engine's `external_coefficients`, and per edge what the
/// run reports about where its number came from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EdgeCoefficients {
    pub ranges: BTreeMap<String, CoefficientRange>,
    pub notes: BTreeMap<String, Value>,
}

/// A `fitted` edge's default history: a year of days, 52 weeks, 8 weeks of hours.
pub fn default_lookback(unit: StepUnit) -> usize {
    match unit {
        StepUnit::Hour => 8 * 7 * 24,
        StepUnit::Day => 365,
        StepUnit::Week => 52,
    }
}

fn edge_refusal(name: &str, why: impl std::fmt::Display) -> DecisionError {
    refuse(&format!("causal.{name}"), "", why.to_string())
}

/// Resolve every `fitted` / `measured` edge of `spec` over `entities` as of `as_of`.
pub async fn resolve(
    spec: &DecisionSpec,
    entities: &[String],
    reader: &dyn SeriesReader,
    as_of: NaiveDateTime,
) -> Result<EdgeCoefficients, DecisionError> {
    let mut out = EdgeCoefficients::default();
    for (name, e) in &spec.causal {
        let (range, note) = match e.source {
            EdgeSource::Assumed => continue,
            EdgeSource::Fitted => {
                let fit = fitted(spec, (name, e), entities, reader, as_of).await?;
                (fit.range, fitted_note(&fit, e, spec.horizon.step))
            }
            EdgeSource::Measured => measured((name, e), reader).await?,
        };
        out.ranges.insert(name.clone(), range);
        out.notes.insert(name.clone(), note);
    }
    Ok(out)
}

/// A `fitted` edge's `fit`: the coefficient, its standard error and `t`, the range the run
/// samples, what the fit read, and whether `fit_only_when` masked it.
pub(crate) fn fitted_note(f: &FittedEdge, e: &CausalEdgeSpec, unit: StepUnit) -> Value {
    json!({
        "coefficient": f.coefficient,
        "std_error": f.std_error,
        "t": f.t,
        "range": { "low": f.range.low, "likely": f.range.likely, "high": f.range.high },
        "observations": f.observations,
        "entities": f.entities,
        "lookback_steps": e.lookback.unwrap_or_else(|| default_lookback(unit)),
        "fitted_without_censoring": e.fit_only_when.is_none(),
    })
}

/// The edge's two histories per entity on one grid, masked, and fitted.
async fn fitted(
    spec: &DecisionSpec,
    (name, e): (&str, &CausalEdgeSpec),
    entities: &[String],
    reader: &dyn SeriesReader,
    as_of: NaiveDateTime,
) -> Result<FittedEdge, DecisionError> {
    let (Some(target), Some(driver), Some(td)) = (&e.measure, &e.driver_measure, &e.time_dimension)
    else {
        return Err(edge_refusal(
            name,
            "a fitted edge needs measure, driver_measure and time_dimension",
        ));
    };
    let unit = spec.horizon.step;
    let grid = Grid::history(
        unit,
        as_of,
        e.lookback.unwrap_or_else(|| default_lookback(unit)),
    );
    let read = |measure: &str, filter: Option<&str>| {
        let measure = measure.to_string();
        let filter = filter.map(str::to_string);
        async move {
            (reader.series(SeriesQuery {
                measure: &measure,
                time_dimension: td,
                entity_key: &spec.entities.key,
                granularity: unit,
                period: grid.period(),
                filter: filter.as_deref(),
            }))
            .await
            .map(|rows| -> BTreeMap<String, Vec<Option<f64>>> {
                rows.iter()
                    .map(|(k, r)| (k.clone(), grid.align(r)))
                    .collect()
            })
            .map_err(|why| read_failed(&format!("causal.{name}"), &format!("`{measure}`"), why))
        }
    };
    let ys = read(target, None).await?;
    let xs = read(driver, None).await?;
    let kept = match &e.fit_only_when {
        Some(f) => Some(read(target, Some(f)).await?),
        None => None,
    };
    let histories = align(entities, grid.len, &xs, &ys, kept.as_ref());
    // A multiply fit scans a grid of profiled sums over every entity's history: CPU work
    // off the async workers.
    let edge = e.clone();
    let fit = tokio::task::spawn_blocking(move || fit_edge(&edge, &histories))
        .await
        .map_err(|why| edge_refusal(name, format!("fitting panicked: {why}")))?;
    fit.map_err(|why| {
        edge_refusal(
            name,
            format!(
                "fitting `{driver}` -> `{target}` over {} steps: {why}",
                grid.len
            ),
        )
    })
}

/// Per entity of the run with any row of either history: both on the grid (a missing
/// bucket is 0, ruling B5′) and the steps `fit_only_when` held (all, without one).
fn align(
    entities: &[String],
    len: usize,
    xs: &BTreeMap<String, Vec<Option<f64>>>,
    ys: &BTreeMap<String, Vec<Option<f64>>>,
    kept: Option<&BTreeMap<String, Vec<Option<f64>>>>,
) -> BTreeMap<String, EdgeHistory> {
    let dense = |v: Option<&Vec<Option<f64>>>| -> Vec<f64> {
        v.map_or_else(
            || vec![0.0; len],
            |v| v.iter().map(|x| x.unwrap_or(0.0)).collect(),
        )
    };
    (entities.iter())
        .filter(|e| xs.contains_key(*e) || ys.contains_key(*e))
        .map(|e| {
            let observed = match kept {
                None => vec![true; len],
                Some(k) => k.get(e).map_or_else(
                    || vec![false; len],
                    |v| v.iter().map(Option::is_some).collect(),
                ),
            };
            let h = EdgeHistory {
                driver: dense(xs.get(e)),
                target: dense(ys.get(e)),
                observed,
            };
            (e.clone(), h)
        })
        .collect()
}

/// The experiment-written slope on the semantic model's `driver_measure → measure` edge.
async fn measured(
    (name, e): (&str, &CausalEdgeSpec),
    reader: &dyn SeriesReader,
) -> Result<(CoefficientRange, Value), DecisionError> {
    let (Some(target), Some(driver)) = (&e.measure, &e.driver_measure) else {
        return Err(edge_refusal(
            name,
            "a measured edge needs measure and driver_measure",
        ));
    };
    let slope = (reader.driver_slope(target, driver).await)
        .map_err(|why| {
            read_failed(
                &format!("causal.{name}"),
                &format!("`{target}`'s drivers"),
                why,
            )
        })?
        .ok_or_else(|| {
            edge_refusal(
                name,
                format!("`{target}` declares no driver edge from `{driver}`"),
            )
        })?;
    let experiments: Vec<&String> = (slope.refs.iter())
        .filter(|r| r.starts_with("experiment:"))
        .collect();
    let edge = format!("the driver edge `{driver}` -> `{target}`");
    let lift_at = (e.effective_form() == EdgeForm::Multiply)
        .then_some(e.at)
        .flatten();
    let shaped = match lift_at {
        Some(_) => slope.log_linear,
        None => slope.linear,
    };
    if !shaped {
        let why = match lift_at {
            Some(_) => "is not a lift per unit (`form: log-linear`), which a multiply edge reads",
            None => "is not a per-unit slope",
        };
        return Err(edge_refusal(name, format!("{edge} {why}")));
    }
    let Some(b) = slope.coefficient.filter(|c| c.is_finite()) else {
        return Err(edge_refusal(name, format!("{edge} carries no coefficient")));
    };
    // A lift per unit `b` (`y ∝ exp(b x)`) is an uplift of `exp(b · at) − 1` at `at`, which
    // is what a multiply edge's `c` is whatever its shape.
    let value = lift_at.map_or(b, |at| (b * at).exp() - 1.0);
    if experiments.is_empty() {
        return Err(edge_refusal(
            name,
            format!(
                "the driver edge `{driver}` -> `{target}` names no `experiment:` ref, so its \
                 coefficient was declared, not measured; use source: assumed with it"
            ),
        ));
    }
    let note = measured_note(value, &experiments, lift_at.map(|_| b));
    Ok((CoefficientRange::fixed(value), note))
}

/// A `measured` edge's `fit`: its coefficient and the experiments that measured it, with
/// the lift per unit it was derived from when the edge reads one (a multiply edge's `at`).
pub(crate) fn measured_note(
    coefficient: f64,
    experiments: &[&String],
    lift_per_unit: Option<f64>,
) -> Value {
    let mut note = json!({ "coefficient": coefficient, "experiments": experiments });
    if let Some(b) = lift_per_unit {
        note["lift_per_unit"] = json!(b);
    }
    note
}
