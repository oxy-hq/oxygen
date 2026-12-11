//! A lever file (`*.control-schema.yml`): what a policy may read, each value's type,
//! bounds and default, written by the team that owns the levers. It stands alone: a
//! decision may reference it for its bounds (`parameters: { schema: … }`), and need not.
//!
//! What becomes a decision parameter: every entry under `levers:` and `constants:` with a
//! scalar type (`int`, `number`, `bool`, `enum`). A group of levers (a mapping of levers
//! with no `type:`) is flattened to `<group>_<lever>`, because a parameter name is an
//! identifier. A `list<…>` lever is not a parameter: it has no range to search, so it is
//! listed in [`ControlSchema::not_searchable`]. `mode:` is the job's switches (enabled, dry
//! run, hours), not a policy's dials, and is checked but never a parameter. The descriptive
//! sections (`metadata`, `target`, `hand_overrides`, `record`) are kept as written.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_yaml::Value;

use super::{ControlSchema, fail};
use crate::keys::Keys;
use crate::spec::{ParameterSpec, SpecError};

/// The descriptive sections are read only so an unknown key is refused; the compiled row
/// keeps the document as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct LeverFile {
    version: u32,
    #[serde(default)]
    metadata: Option<Value>,
    #[serde(default)]
    target: Option<Value>,
    #[serde(default)]
    mode: BTreeMap<String, Value>,
    levers: BTreeMap<String, Value>,
    #[serde(default)]
    hand_overrides: Option<Value>,
    #[serde(default)]
    constants: BTreeMap<String, Value>,
    #[serde(default)]
    record: Option<Value>,
}

/// One declared value, as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    #[serde(rename = "type")]
    kind: String,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
    max_step: Option<f64>,
    default: Value,
    values: Option<Vec<String>>,
    max_items: Option<u64>,
    #[allow(dead_code)]
    unit: Option<String>,
    #[allow(dead_code)]
    note: Option<String>,
}

/// What one entry is once read.
enum Read {
    Parameter(ParameterSpec),
    List,
}

pub(super) fn parse(root: Value, keys: &mut Keys) -> Result<ControlSchema, SpecError> {
    let file: LeverFile = keys.read("", root).map_err(fail)?;
    let mut problems = vec![];
    if file.version != 1 {
        problems.push(format!(
            "version: {} is not a lever file version this server reads (1)",
            file.version
        ));
    }
    let mut out = ControlSchema::default();
    for (section, entries) in [("levers", &file.levers), ("constants", &file.constants)] {
        for (name, at, value) in flatten(section, entries, &mut problems) {
            let parsed = entry(keys, &at, value).and_then(|e| read(&at, e));
            add_entry(&mut out, &mut problems, name, &at, parsed);
        }
    }
    for (name, value) in &file.mode {
        let at = format!("mode.{name}");
        if let Err(more) = entry(keys, &at, value).and_then(|e| read(&at, e)) {
            problems.extend(more);
        }
    }
    match problems.is_empty() {
        true => Ok(out),
        false => Err(SpecError { problems }),
    }
}

/// One flattened entry into `out`: refused (named in `problems`) when it repeats a name,
/// is not an identifier or does not read; a list lever is kept as not searchable.
fn add_entry(
    out: &mut ControlSchema,
    problems: &mut Vec<String>,
    name: String,
    at: &str,
    parsed: Result<Read, Vec<String>>,
) {
    if out.parameters.contains_key(&name) || out.not_searchable.contains_key(&name) {
        problems.push(format!("{at}: `{name}` is declared twice"));
        return;
    }
    if !crate::spec::is_identifier(&name) {
        problems.push(format!(
            "{at}: `{name}` is not an identifier (a letter or `_`, then letters, digits or `_`)"
        ));
        return;
    }
    match parsed {
        Ok(Read::Parameter(p)) => {
            problems.extend(engine_problems(at, &name, &p));
            out.parameters.insert(name, p);
        }
        Ok(Read::List) => {
            let why = format!(
                "`{name}` is a list lever: it has no range to search, so the policy reads its \
                 live value from the app"
            );
            out.not_searchable.insert(name, why);
        }
        Err(more) => problems.extend(more),
    }
}

/// What the engine refuses in a parameter (a zero step, a default off its step, too many
/// levels…), named at the lever, so a lever file the engine cannot use fails its own compile
/// rather than every decision that references it.
fn engine_problems(at: &str, name: &str, p: &ParameterSpec) -> Vec<String> {
    let mut out = vec![];
    crate::spec::validate_parameter(name, p, &mut out);
    let prefix = format!("parameters.{name}");
    (out.into_iter())
        .map(|l| match l.strip_prefix(&prefix) {
            Some(rest) => format!("{at}{rest}"),
            None => format!("{at}: {l}"),
        })
        .collect()
}

/// Every entry of `section` as `(parameter name, path for messages, value)`, with one level
/// of grouping flattened to `<group>_<lever>`.
fn flatten<'a>(
    section: &str,
    entries: &'a BTreeMap<String, Value>,
    problems: &mut Vec<String>,
) -> Vec<(String, String, &'a Value)> {
    let mut out = vec![];
    for (name, value) in entries {
        let at = format!("{section}.{name}");
        let Some(map) = value.as_mapping() else {
            problems.push(format!("{at}: a lever is a mapping with a `type:`"));
            continue;
        };
        if map.contains_key("type") {
            out.push((name.clone(), at, value));
            continue;
        }
        for (inner, v) in map {
            let Some(inner) = inner.as_str() else {
                problems.push(format!("{at}: a group's keys are lever names"));
                continue;
            };
            out.push((format!("{name}_{inner}"), format!("{at}.{inner}"), v));
        }
    }
    out
}

/// One declared value as written, in the parse's mode.
fn entry(keys: &mut Keys, at: &str, value: &Value) -> Result<Entry, Vec<String>> {
    (keys.read(at, value.clone())).map_err(|e| vec![format!("{at}: {e}")])
}

fn read(at: &str, e: Entry) -> Result<Read, Vec<String>> {
    let mut p = vec![];
    only_keys(at, &e, &mut p);
    let read = match e.kind.as_str() {
        "int" => Read::Parameter(int(at, &e, &mut p)),
        "number" => Read::Parameter(number(at, &e, &mut p)),
        "bool" => Read::Parameter(ParameterSpec::Bool {
            default: e.default.as_bool().unwrap_or_else(|| {
                p.push(format!("{at}.default must be true or false"));
                false
            }),
        }),
        "enum" => Read::Parameter(enumeration(at, &e, &mut p)),
        k if k.starts_with("list<") && k.ends_with('>') => {
            list(at, &e, &k[5..k.len() - 1], &mut p);
            Read::List
        }
        other => {
            p.push(format!(
                "{at}.type `{other}` is not one of int, number, bool, enum, list<…>"
            ));
            Read::List
        }
    };
    match p.is_empty() {
        true => Ok(read),
        false => Err(p),
    }
}

/// `min` and `max` both present, finite and ordered, with `default` inside them.
fn range(at: &str, e: &Entry, default: Option<f64>, p: &mut Vec<String>) -> (f64, f64) {
    let (Some(min), Some(max)) = (e.min, e.max) else {
        p.push(format!("{at}: a `{}` lever needs `min` and `max`", e.kind));
        return (0.0, 0.0);
    };
    if !min.is_finite() || !max.is_finite() || min > max {
        p.push(format!("{at}: min {min} and max {max} are not a range"));
    }
    match default {
        Some(d) if d < min || d > max => {
            p.push(format!("{at}.default {d} is outside [{min}, {max}]"))
        }
        Some(_) => {}
        None => p.push(format!("{at}.default must be a number")),
    }
    (min, max)
}

fn whole(at: &str, what: &str, v: f64, p: &mut Vec<String>) -> i64 {
    // 2^63: the first value past i64, where `as` would saturate.
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    if v.fract() != 0.0 || !v.is_finite() {
        p.push(format!("{at}.{what} {v} is not a whole number"));
    } else if !(-LIMIT..LIMIT).contains(&v) {
        p.push(format!(
            "{at}.{what} {v} is out of range for a whole number"
        ));
    }
    v as i64
}

fn int(at: &str, e: &Entry, p: &mut Vec<String>) -> ParameterSpec {
    let default = e.default.as_f64();
    let (min, max) = range(at, e, default, p);
    ParameterSpec::Int {
        min: whole(at, "min", min, p),
        max: whole(at, "max", max, p),
        default: whole(at, "default", default.unwrap_or(0.0), p),
        max_step: e.max_step.map(|s| whole(at, "max_step", s, p)),
    }
}

fn number(at: &str, e: &Entry, p: &mut Vec<String>) -> ParameterSpec {
    let default = e.default.as_f64();
    let (min, max) = range(at, e, default, p);
    ParameterSpec::Number {
        min,
        max,
        step: e.step,
        default: default.unwrap_or(0.0),
        max_step: e.max_step,
    }
}

fn enumeration(at: &str, e: &Entry, p: &mut Vec<String>) -> ParameterSpec {
    let values = e.values.clone().unwrap_or_default();
    let default = e.default.as_str().unwrap_or_default().to_string();
    if !values.contains(&default) {
        p.push(format!(
            "{at}.default `{default}` is not one of its `values`"
        ));
    }
    ParameterSpec::Enum { values, default }
}

/// A key that belongs to another type is refused, not ignored: `values:` on an int, or
/// `min:` on a bool, would otherwise read as a range nobody declared.
fn only_keys(at: &str, e: &Entry, p: &mut Vec<String>) {
    let kind = e.kind.as_str();
    let list_of_int = kind == "list<int>";
    let allowed = |key: &str| match kind {
        "int" => matches!(key, "min" | "max" | "max_step"),
        "number" => matches!(key, "min" | "max" | "step" | "max_step"),
        "enum" => key == "values",
        "bool" => false,
        _ if kind.starts_with("list<") => {
            key == "max_items" || (list_of_int && matches!(key, "min" | "max"))
        }
        _ => true,
    };
    let present = [
        ("min", e.min.is_some()),
        ("max", e.max.is_some()),
        ("step", e.step.is_some()),
        ("max_step", e.max_step.is_some()),
        ("values", e.values.is_some()),
        ("max_items", e.max_items.is_some()),
    ];
    for (key, _) in present.iter().filter(|(k, set)| *set && !allowed(k)) {
        p.push(format!("{at}.{key}: a `{kind}` lever has no {key}"));
    }
}

/// A list's default is a sequence no longer than `max_items`; a `list<int>`'s items sit
/// inside `min`/`max` when those are given.
fn list(at: &str, e: &Entry, item: &str, p: &mut Vec<String>) {
    let Some(items) = e.default.as_sequence() else {
        p.push(format!("{at}.default must be a list"));
        return;
    };
    if let Some(n) = e.max_items
        && items.len() as u64 > n
    {
        p.push(format!(
            "{at}.default has {} items, over max_items {n}",
            items.len()
        ));
    }
    if item != "int" {
        return;
    }
    for v in items {
        match v.as_f64() {
            Some(x) if e.min.is_some_and(|m| x < m) || e.max.is_some_and(|m| x > m) => {
                p.push(format!("{at}.default item {x} is outside its min/max"))
            }
            Some(_) => {}
            None => p.push(format!("{at}.default item {v:?} is not a number")),
        }
    }
}
