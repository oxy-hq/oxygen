//! Resolution: a decision file plus its control schema become the inline-shape spec.

use std::collections::BTreeMap;

use super::{ControlSchema, DecisionFile, ParametersDecl, SearchNarrowing};
use crate::spec::{DecisionSpec, InputSourceKind, ParameterSpec, SpecError};

/// The spec phase 1 runs, validated. The inline form passes through (`control` is unused);
/// the reference form takes its parameters from `control`, narrowed by `search:`, and holds
/// every parameter `search:` leaves out at its live value (`spec.held`). Every problem is
/// listed.
pub fn resolve(
    file: &DecisionFile,
    control: Option<&ControlSchema>,
) -> Result<DecisionSpec, SpecError> {
    let mut spec = file.spec.clone();
    match &file.parameters {
        ParametersDecl::Inline(parameters) => spec.parameters = parameters.clone(),
        ParametersDecl::Schema { schema, search } => {
            let Some(control) = control else {
                return Err(SpecError {
                    problems: vec![format!(
                        "parameters.schema `{schema}` needs its control schema, which was not supplied"
                    )],
                });
            };
            let (parameters, problems) = narrow(control, search);
            if !problems.is_empty() {
                return Err(SpecError { problems });
            }
            spec.held.extend(
                parameters
                    .keys()
                    .filter(|name| !search.contains_key(*name))
                    .cloned(),
            );
            spec.per_entity.extend(
                (search.iter())
                    .filter(|(_, n)| n.per_entity == Some(true))
                    .map(|(name, _)| name.clone()),
            );
            spec.live_bounds = (control.parameters.iter())
                .filter_map(|(name, p)| Some((name.clone(), schema_bounds(p)?)))
                .collect();
            spec.parameters = parameters;
        }
    }
    let mut problems = vec![];
    problems.extend(time_dimension_problems(&spec));
    problems.extend(forecast_problems(&spec));
    problems.extend(lookback_problems(&spec));
    if let Err(e) = crate::spec::validate(&spec) {
        problems.extend(e.problems);
    }
    match problems.is_empty() {
        true => Ok(spec),
        false => Err(SpecError { problems }),
    }
}

/// A platform input reads its series bucketed by a `time_dimension`, and inputs sharing one
/// are resampled on the same dates (R-b2); a `custom` input reads nothing.
fn time_dimension_problems(spec: &DecisionSpec) -> Vec<String> {
    (spec.inputs.iter())
        .filter(|(_, i)| i.source != InputSourceKind::Custom)
        .filter(|(_, i)| {
            !i.params
                .get("time_dimension")
                .is_some_and(|v| v.is_string())
        })
        .map(|(name, i)| {
            let source = format!("{:?}", i.source).to_lowercase();
            format!(
                "inputs.{name}: a `{source}` input needs `time_dimension` (the time dimension \
                 its measure is bucketed by)"
            )
        })
        .collect()
}

/// A `forecast` input needs an error model: `error_measure` (learned) or `spread` (declared).
fn forecast_problems(spec: &DecisionSpec) -> Vec<String> {
    let mut problems = vec![];
    for (name, input) in &spec.inputs {
        if input.source != InputSourceKind::Forecast {
            continue;
        }
        let at = format!("inputs.{name}");
        if !input.params.contains_key("error_measure") && !input.params.contains_key("spread") {
            problems.push(format!(
                "{at}: a forecast input needs an error model: `error_measure` (the \
                 customer's past forecasts) or `spread: {{ relative: <sigma/level> }}`"
            ));
        }
        if let Some(spread) = input.params.get("spread") {
            let relative = spread.get("relative").and_then(serde_yaml::Value::as_f64);
            if !relative.is_some_and(|r| r.is_finite() && r >= 0.0) {
                problems.push(format!("{at}.spread.relative must be a finite number >= 0"));
            }
        }
    }
    problems
}

/// The most history a platform input may declare, in steps.
pub const MAX_LOOKBACK: usize = 5000;

/// A declared `lookback` over [`MAX_LOOKBACK`] steps is refused (ruling B12′): the history
/// read and every grid sized by it stay bounded, and no date arithmetic ever meets a huge
/// one. The horizon does not bound it; the pre-fetch cell check bounds the cost. A
/// `lookback` that is not a whole number is the run's to refuse (it says so naming the input).
fn lookback_problems(spec: &DecisionSpec) -> Vec<String> {
    (spec.inputs.iter())
        .filter(|(_, i)| i.source != InputSourceKind::Custom)
        .filter_map(|(name, i)| {
            let n = i.params.get("lookback")?.as_u64()?;
            (n > MAX_LOOKBACK as u64).then(|| {
                format!("inputs.{name}.lookback: {n} steps is over the limit of {MAX_LOOKBACK}")
            })
        })
        .collect()
}

fn narrow(
    control: &ControlSchema,
    search: &BTreeMap<String, SearchNarrowing>,
) -> (BTreeMap<String, ParameterSpec>, Vec<String>) {
    let schema = &control.parameters;
    let mut problems = vec![];
    let mut out = schema.clone();
    for (name, n) in search {
        if let Some(why) = control.not_searchable.get(name) {
            problems.push(format!("parameters.search.{name}: {why}"));
            continue;
        }
        let Some(base) = schema.get(name) else {
            problems.push(format!(
                "parameters.search.{name} is not in the control schema"
            ));
            continue;
        };
        match narrowed(name, base, n) {
            Ok(p) => {
                out.insert(name.clone(), p);
            }
            Err(more) => problems.extend(more),
        }
    }
    (out, problems)
}

/// `base` tightened by `n`, or every way `n` widens it or does not fit its type.
fn narrowed(
    name: &str,
    base: &ParameterSpec,
    n: &SearchNarrowing,
) -> Result<ParameterSpec, Vec<String>> {
    let at = format!("parameters.search.{name}");
    let mut problems = vec![];
    for (what, v) in [("min", n.min), ("max", n.max), ("step", n.step)] {
        if v.is_some_and(|v| !v.is_finite()) {
            problems.push(format!("{at}.{what} must be a finite number"));
        }
    }
    let out = match base {
        ParameterSpec::Number {
            min,
            max,
            step,
            default,
            max_step,
        } => {
            let (lo, hi) = (n.min.unwrap_or(*min), n.max.unwrap_or(*max));
            bounds(&at, (*min, *max), n.min, n.max, &mut problems);
            ParameterSpec::Number {
                min: lo,
                max: hi,
                step: n.step.or(*step),
                default: *default,
                max_step: *max_step,
            }
        }
        ParameterSpec::Int {
            min,
            max,
            default,
            max_step,
        } => {
            let whole = |what: &str, v: Option<f64>, problems: &mut Vec<String>| match v {
                Some(v) if v.fract() != 0.0 || !v.is_finite() => {
                    problems.push(format!("{at}.{what} {v} is not a whole number"));
                    None
                }
                other => other.map(|v| v as i64),
            };
            let (req_min, req_max) = (
                whole("min", n.min, &mut problems),
                whole("max", n.max, &mut problems),
            );
            bounds(
                &at,
                (*min as f64, *max as f64),
                req_min.map(|v| v as f64),
                req_max.map(|v| v as f64),
                &mut problems,
            );
            if n.step.is_some() {
                problems.push(format!("{at}.step: an int parameter has no step"));
            }
            ParameterSpec::Int {
                min: req_min.unwrap_or(*min),
                max: req_max.unwrap_or(*max),
                default: *default,
                max_step: *max_step,
            }
        }
        ParameterSpec::Bool { .. } | ParameterSpec::Enum { .. } => {
            let kind = if matches!(base, ParameterSpec::Bool { .. }) {
                "bool"
            } else {
                "enum"
            };
            for (what, v) in [("min", n.min), ("max", n.max), ("step", n.step)] {
                if v.is_some() {
                    problems.push(format!("{at}.{what}: a {kind} parameter has no {what}"));
                }
            }
            base.clone()
        }
    };
    match problems.is_empty() {
        true => Ok(out),
        false => Err(problems),
    }
}

/// A requested bound must lie inside the schema's `[lo, hi]`.
fn bounds(
    at: &str,
    (lo, hi): (f64, f64),
    min: Option<f64>,
    max: Option<f64>,
    problems: &mut Vec<String>,
) {
    for (what, requested) in [("min", min), ("max", max)] {
        if let Some(v) = requested
            && (v < lo || v > hi)
        {
            problems.push(format!(
                "{at}.{what} {v} is outside the schema's bounds [{lo}, {hi}] (schema min {lo}, max {hi}); a decision may only narrow them"
            ));
        }
    }
}

/// A number's or int's `[min, max]`.
fn schema_bounds(p: &ParameterSpec) -> Option<(f64, f64)> {
    match p {
        ParameterSpec::Number { min, max, .. } => Some((*min, *max)),
        ParameterSpec::Int { min, max, .. } => Some((*min as f64, *max as f64)),
        _ => None,
    }
}
