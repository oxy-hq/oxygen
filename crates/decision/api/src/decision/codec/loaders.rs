//! The JSON the loaders answer (`initialState`, `currentParameters`), and a
//! candidate between its JSON form and the engine's encoding.
//!
//! A candidate is encoded the way the engine reads parameters: `number` and
//! `int` as is, `bool` as 0 / 1, `enum` as the index into its `values`. An
//! unknown parameter, or a value of the wrong type, is an error naming it.
//!
//! **[format]** `initialState(ctx, entities)` answers, one value per entity in
//! the order `entities` was given:
//!
//! ```text
//! { state: { <field>: number[] }, attributes?: { <name>: number[] },
//!   history?: { <series>: number[][] /* per entity, most recent last */ },
//!   forecast?: { steps: n, series: { <name>: number[][] /* per entity, n values */ } } }
//! ```
//!
//! `currentParameters(ctx)` answers `{ values?: { <param>: value },
//! overrides?: [{ entity, parameter, value }] }`, or nothing.

use std::collections::BTreeMap;

use oxy_decision::module::Forecast;
use oxy_decision::spec::{ParameterSpec, StateType};
use oxy_decision::{Candidate, DecisionSpec, Frame, InitialState, Override};
use serde_json::{Map, Value};

fn describe(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// One parameter value, encoded for the engine.
pub fn encode_value(spec: &DecisionSpec, name: &str, value: &Value) -> Result<f64, String> {
    let param = spec
        .parameters
        .get(name)
        .ok_or_else(|| format!("no parameter named `{name}`"))?;
    let wrong = |want: &str| format!("parameter `{name}` takes {want}, not {}", describe(value));
    match param {
        ParameterSpec::Number { .. } => (value.as_f64())
            .filter(|v| v.is_finite())
            .ok_or_else(|| wrong("a number")),
        ParameterSpec::Int { .. } => (value.as_f64())
            .filter(|v| v.is_finite() && v.fract() == 0.0)
            .ok_or_else(|| wrong("a whole number")),
        ParameterSpec::Bool { .. } => (value.as_bool())
            .map(|b| if b { 1.0 } else { 0.0 })
            .ok_or_else(|| wrong("a boolean")),
        ParameterSpec::Enum { values, .. } => {
            let given = value.as_str().ok_or_else(|| wrong("one of its values"))?;
            (values.iter().position(|v| v == given))
                .map(|i| i as f64)
                .ok_or_else(|| {
                    format!(
                        "parameter `{name}` has no value `{given}` (expected one of {})",
                        values.join(", ")
                    )
                })
        }
    }
}

/// A candidate from its JSON form (`{ <param>: value }`).
pub fn encode_candidate(
    spec: &DecisionSpec,
    values: &Map<String, Value>,
) -> Result<Candidate, String> {
    (values.iter())
        .map(|(name, v)| Ok((name.clone(), encode_value(spec, name, v)?)))
        .collect()
}

/// A run's given candidates, each named by its 1-based position when it does not encode.
/// The start route refuses with this (400) and the executor fails with it: one check.
pub fn encode_candidates(
    spec: &DecisionSpec,
    candidates: &[Map<String, Value>],
) -> Result<Vec<Candidate>, String> {
    (candidates.iter().enumerate())
        .map(|(i, c)| encode_candidate(spec, c).map_err(|e| format!("candidate {}: {e}", i + 1)))
        .collect()
}

/// A candidate back to its JSON form: `int` as an integer, `bool` as a
/// boolean, `enum` as its value.
pub fn decode_candidate(
    spec: &DecisionSpec,
    candidate: &Candidate,
) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (name, &v) in candidate {
        let param = spec
            .parameters
            .get(name)
            .ok_or_else(|| format!("no parameter named `{name}`"))?;
        let value = match param {
            ParameterSpec::Number { .. } => serde_json::Number::from_f64(v)
                .map(Value::Number)
                .ok_or_else(|| format!("parameter `{name}` is {v}, not a finite number"))?,
            ParameterSpec::Int { .. } => Value::from(v as i64),
            ParameterSpec::Bool { .. } => Value::Bool(v != 0.0),
            ParameterSpec::Enum { values, .. } => (values.get(v as usize))
                .filter(|_| v >= 0.0 && v.fract() == 0.0)
                .map(|s| Value::String(s.clone()))
                .ok_or_else(|| format!("parameter `{name}` has no value at index {v}"))?,
        };
        out.insert(name.clone(), value);
    }
    Ok(out)
}

/// What `currentParameters` said: the live values (`None` → the spec
/// defaults) and the hand overrides in force.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CurrentParameters {
    pub values: Option<Candidate>,
    pub overrides: Vec<Override>,
    /// `entity_values`: each entity's own live value of a `per_entity` parameter, where it
    /// differs from `values`. The per-entity search builds that entity's levels around it.
    pub entity_live: Vec<Override>,
}

fn object<'v>(v: &'v Value, what: &str) -> Result<&'v Map<String, Value>, String> {
    v.as_object()
        .ok_or_else(|| format!("{what} is {}, not an object", describe(v)))
}

/// `currentParameters`' answer, encoded.
pub fn current_parameters_from_json(
    spec: &DecisionSpec,
    answer: &Value,
) -> Result<CurrentParameters, String> {
    if answer.is_null() {
        return Ok(CurrentParameters::default());
    }
    let answer = object(answer, "the answer")?;
    let values = match answer.get("values") {
        None | Some(Value::Null) => None,
        Some(v) => Some(encode_candidate(spec, object(v, "`values`")?)?),
    };
    let rows = |key: &str| -> Result<Vec<Override>, String> {
        match answer.get(key) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => (items.iter().enumerate())
                .map(|(i, item)| row_of(spec, key, i, item))
                .collect(),
            Some(v) => Err(format!("`{key}` is {}, not an array", describe(v))),
        }
    };
    Ok(CurrentParameters {
        values,
        overrides: rows("overrides")?,
        entity_live: rows("entity_values")?,
    })
}

/// One `{ entity, parameter, value }` row of `key`.
fn row_of(spec: &DecisionSpec, key: &str, i: usize, item: &Value) -> Result<Override, String> {
    let item = object(item, &format!("{key}[{i}]"))?;
    let text = |field: &str| {
        (item.get(field).and_then(Value::as_str))
            .map(str::to_string)
            .ok_or_else(|| format!("{key}[{i}].{field} is not a string"))
    };
    let (entity, parameter) = (text("entity")?, text("parameter")?);
    let value = item.get("value").unwrap_or(&Value::Null);
    let value = encode_value(spec, &parameter, value)
        .map_err(|why| format!("{key}[{i}] (entity `{entity}`): {why}"))?;
    Ok(Override {
        entity,
        parameter,
        value,
    })
}

/// A number per entity: a number, or a boolean as 0 / 1.
fn number(v: &Value, what: &dyn Fn() -> String) -> Result<f64, String> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        _ => (v.as_f64()).ok_or_else(|| format!("{} is {}, not a number", what(), describe(v))),
    }
}

fn numbers(v: &Value, what: &str) -> Result<Vec<f64>, String> {
    let items = v
        .as_array()
        .ok_or_else(|| format!("{what} is {}, not an array", describe(v)))?;
    (items.iter().enumerate())
        .map(|(i, x)| number(x, &|| format!("{what}[{i}]")))
        .collect()
}

/// `group.<name>`: one number per entity.
fn per_entity(group: &str, v: Option<&Value>, entities: usize) -> Result<Frame, String> {
    let mut frame = Frame::new(entities);
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(frame);
    };
    for (name, col) in object(v, &format!("`{group}`"))? {
        let col = numbers(col, &format!("{group}.{name}"))?;
        if col.len() != entities {
            return Err(format!(
                "{group}.{name} has {} values; there are {entities} entities",
                col.len()
            ));
        }
        frame.insert(name, col).map_err(|e| e.to_string())?;
    }
    Ok(frame)
}

/// `group.<name>`: one array per entity.
fn series(group: &str, v: Option<&Value>) -> Result<BTreeMap<String, Vec<Vec<f64>>>, String> {
    let mut out = BTreeMap::new();
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(out);
    };
    for (name, rows) in object(v, &format!("`{group}`"))? {
        let what = format!("{group}.{name}");
        let rows = rows
            .as_array()
            .ok_or_else(|| format!("{what} is {}, not an array per entity", describe(rows)))?;
        let rows = (rows.iter().enumerate())
            .map(|(e, r)| numbers(r, &format!("{what}[{e}]")))
            .collect::<Result<_, _>>()?;
        out.insert(name.clone(), rows);
    }
    Ok(out)
}

fn forecast_of(v: Option<&Value>, entities: usize) -> Result<Option<Forecast>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let v = object(v, "`forecast`")?;
    let steps = (v.get("steps").and_then(Value::as_u64))
        .ok_or_else(|| "forecast.steps is not a whole number".to_string())?
        as usize;
    let mut out = BTreeMap::new();
    for (name, rows) in series("forecast.series", v.get("series"))? {
        if rows.len() != entities || rows.iter().any(|r| r.len() != steps) {
            return Err(format!(
                "forecast.series.{name} must hold {steps} values for each of {entities} entities"
            ));
        }
        out.insert(name, rows.concat());
    }
    Ok(Some(Forecast { steps, series: out }))
}

/// `initialState`'s answer for `entities`, in their order. Every `int` /
/// `number` state field must be there, and nothing else: delay lines start
/// empty.
pub fn initial_state_from_json(
    spec: &DecisionSpec,
    entities: &[String],
    answer: &Value,
) -> Result<InitialState, String> {
    let answer = object(answer, "the answer")?;
    let state = per_entity("state", answer.get("state"), entities.len())?;
    let declared = |name: &str| spec.state.get(name).filter(|ty| **ty != StateType::Delay);
    if let Some(extra) = state.names().find(|n| declared(n).is_none()) {
        return Err(format!("state.{extra} is not an int or number state field"));
    }
    let missing = (spec.state.iter())
        .find(|(name, ty)| **ty != StateType::Delay && state.get(name).is_none());
    if let Some((name, _)) = missing {
        return Err(format!("state.{name} is missing"));
    }
    Ok(InitialState {
        state,
        attributes: per_entity("attributes", answer.get("attributes"), entities.len())?,
        history: series("history", answer.get("history"))?,
        forecast: forecast_of(answer.get("forecast"), entities.len())?,
    })
}
