//! Semantic checks over a deserialized spec. Each problem is one line naming
//! the field; all are collected.

use std::collections::BTreeMap;

use serde_yaml::Value;

use super::{CausalEdgeSpec, DecisionSpec, EdgeForm, MetricSpec, ParameterSpec, RangeSpec};
use crate::expr;
use crate::limits::{MAX_LEVELS, quantile_key, stepped_count};

/// The longest `history.length`, in steps.
pub const MAX_HISTORY: usize = 10_000;
/// The largest `seed`: the module receives it as a JavaScript number, exact only up to
/// `2^53 - 1` (`Number.MAX_SAFE_INTEGER`); a larger one would reach it rounded.
pub const MAX_SEED: u64 = (1 << 53) - 1;
/// The longest horizon a decision may plan, in steps (ruling B12′): every grid and the
/// forecast view are sized by it, so a huge one is refused before any date arithmetic.
pub const MAX_HORIZON: usize = 5000;

/// Inspect the raw YAML for constructs a later phase resolves, report them in
/// the plan's words, and strip them so the rest still deserializes.
pub(super) fn refuse_deferred(root: &mut Value) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(params) = root.get_mut("parameters").and_then(Value::as_mapping_mut) else {
        return problems;
    };
    if params.contains_key("schema") {
        problems.push(
            "parameters.schema is resolved by the runtime (phase 2); pass resolved parameters"
                .into(),
        );
        params.remove("schema");
        params.remove("search");
    }
    problems
}

/// Move each inline parameter's `per_entity: true` to the spec's `per_entity` list, so the
/// parameter deserializes. `spec::parse` and `file::parse_file` both read it this way.
pub(crate) fn move_per_entity(root: &mut Value) -> Vec<String> {
    let mut problems = Vec::new();
    let mut per_entity = Vec::new();
    let Some(params) = root.get_mut("parameters").and_then(Value::as_mapping_mut) else {
        return problems;
    };
    for (name, def) in params.iter_mut() {
        let Some(map) = def.as_mapping_mut() else {
            continue;
        };
        let name = name.as_str().unwrap_or("?");
        match map.remove("per_entity") {
            None | Some(Value::Bool(false)) => {}
            Some(Value::Bool(true)) => per_entity.push(Value::from(name)),
            Some(other) => problems.push(format!(
                "parameters.{name}.per_entity must be true or false, got `{}`",
                serde_yaml::to_string(&other).unwrap_or_default().trim()
            )),
        }
    }
    if !per_entity.is_empty()
        && let Some(map) = root.as_mapping_mut()
    {
        let list = map
            .entry("per_entity".into())
            .or_insert_with(|| Value::Sequence(vec![]));
        if let Some(seq) = list.as_sequence_mut() {
            seq.extend(per_entity);
        }
    }
    problems
}

pub(super) fn validate(spec: &DecisionSpec) -> Vec<String> {
    let mut p = Vec::new();
    unique_names(spec, &mut p);
    shape(spec, &mut p);
    for (name, param) in &spec.parameters {
        match spec.live_bounds.get(name) {
            Some(&schema) => parameter_within(name, param, Some(schema), &mut p),
            None => parameter(name, param, &mut p),
        }
    }
    names_parameters(spec, &mut p);
    if let Some(h) = &spec.history {
        history(spec, h, &mut p);
    }
    for (name, edge) in &spec.causal {
        causal_edge(spec, name, edge, &mut p);
    }
    quantiles(&spec.quantiles, &mut p);
    goal_and_expressions(spec, &mut p);
    if let Some(b) = &spec.backtest {
        backtest(spec, b, &mut p);
    }
    p
}

/// The horizon, scenario count and policies.
fn shape(spec: &DecisionSpec, p: &mut Vec<String>) {
    if spec.horizon.length < 1 {
        p.push("horizon.length must be at least 1".into());
    }
    if spec.horizon.length > MAX_HORIZON {
        p.push(format!(
            "horizon.length {} exceeds the limit of {MAX_HORIZON} steps",
            spec.horizon.length
        ));
    }
    if spec.scenarios < 1 {
        p.push("scenarios must be at least 1".into());
    }
    if spec.seed > MAX_SEED {
        p.push(format!(
            "seed {} is over {MAX_SEED}, the largest a module receives exactly (a JavaScript \
             number)",
            spec.seed
        ));
    }
    if spec.policies.is_empty() {
        p.push("policies must list at least one export".into());
    }
}

/// `held` and `per_entity` name parameters.
fn names_parameters(spec: &DecisionSpec, p: &mut Vec<String>) {
    for (key, names) in [("held", &spec.held), ("per_entity", &spec.per_entity)] {
        for name in names {
            if !spec.parameters.contains_key(name) {
                p.push(format!("{key}: `{name}` is not a parameter"));
            }
        }
    }
}

/// `history`: within its limit, over inputs and outputs only.
fn history(spec: &DecisionSpec, h: &super::HistorySpec, p: &mut Vec<String>) {
    if h.length > MAX_HISTORY {
        p.push(format!(
            "history.length {} exceeds the limit of {MAX_HISTORY} steps",
            h.length
        ));
    }
    for s in &h.series {
        if !spec.inputs.contains_key(s) && !spec.outputs.contains(s) {
            p.push(format!(
                "history.series `{s}` is neither an input nor an output"
            ));
        }
    }
}

/// `backtest.compare` maps declared outputs to `view.measure` names.
fn backtest(spec: &DecisionSpec, b: &super::BacktestSpec, p: &mut Vec<String>) {
    if b.time_dimension.trim().is_empty() {
        p.push("backtest.time_dimension must name a time dimension".into());
    }
    if b.compare.is_empty() {
        p.push("backtest.compare must map at least one output to a measure".into());
    }
    observed_actions(b, p);
    observable(b, p);
    for (output, measure) in &b.compare {
        if !spec.outputs.contains(output) {
            p.push(format!("backtest.compare: `{output}` is not an output"));
        }
        if !is_view_measure(measure) {
            p.push(format!(
                "backtest.compare.{output}: `{measure}` is not a `view.measure` name"
            ));
        }
    }
}

/// `view.measure`: two non-empty parts.
fn is_view_measure(m: &str) -> bool {
    m.split_once('.')
        .is_some_and(|(v, x)| !v.is_empty() && !x.is_empty())
}

/// `backtest.observed_actions`: each `measure` and `when` a `view.measure` name.
fn observed_actions(b: &super::BacktestSpec, p: &mut Vec<String>) {
    for (action, o) in &b.observed_actions {
        let keys = [("measure", Some(&o.measure)), ("when", o.when.as_ref())];
        for (key, m) in keys.into_iter().filter_map(|(k, m)| Some((k, m?))) {
            if !is_view_measure(m) {
                p.push(format!(
                    "backtest.observed_actions.{action}.{key}: `{m}` is not a `view.measure` name"
                ));
            }
        }
    }
}

/// `backtest.observable`: a compared output, read from a `view.measure` name.
fn observable(b: &super::BacktestSpec, p: &mut Vec<String>) {
    for (output, m) in &b.observable {
        if !b.compare.contains_key(output) {
            p.push(format!(
                "backtest.observable.{output}: `{output}` is not a compared output (`backtest.compare`)"
            ));
        }
        if !is_view_measure(m) {
            p.push(format!(
                "backtest.observable.{output}: `{m}` is not a `view.measure` name"
            ));
        }
    }
}

/// Each quantile's summary key (`p50`) must be its own and within `p1`..`p99`.
fn quantiles(qs: &[f64], p: &mut Vec<String>) {
    let mut keys: BTreeMap<String, f64> = BTreeMap::new();
    for &q in qs {
        if !(q > 0.0 && q < 1.0) {
            p.push(format!("quantiles: {q} is not strictly between 0 and 1"));
            continue;
        }
        let key = quantile_key(q);
        if key == "p0" || key == "p100" {
            p.push(format!(
                "quantiles: {q} rounds to the key `{key}`; keys must lie in p1..p99"
            ));
        } else if let Some(prev) = keys.get(&key) {
            p.push(format!(
                "quantiles: {q} and {prev} share the key `{key}`; each needs its own"
            ));
        } else {
            keys.insert(key, q);
        }
    }
}

fn unique_names(spec: &DecisionSpec, p: &mut Vec<String>) {
    let mut seen: BTreeMap<String, &'static str> = BTreeMap::new();
    let mut note = |kind: &'static str, name: &str| {
        if let Some(prev) = seen.get(name) {
            p.push(format!(
                "name `{name}` is used by both {prev} and {kind}; names must be unique across \
                 inputs, state, outputs, parameters and causal edges"
            ));
        } else {
            seen.insert(name.to_string(), kind);
        }
    };
    spec.inputs.keys().for_each(|n| note("inputs", n));
    spec.state.keys().for_each(|n| note("state", n));
    spec.outputs.iter().for_each(|n| note("outputs", n));
    spec.parameters.keys().for_each(|n| note("parameters", n));
    spec.causal.iter().for_each(|(n, _)| note("causal", n));
    let names = (spec.inputs.keys().map(|n| ("inputs", n)))
        .chain(spec.state.keys().map(|n| ("state", n)))
        .chain(spec.outputs.iter().map(|n| ("outputs", n)))
        .chain(spec.parameters.keys().map(|n| ("parameters", n)))
        .chain(spec.causal.iter().map(|(n, _)| ("causal", n)))
        .chain(spec.metrics.keys().map(|n| ("metrics", n)));
    for (kind, name) in names.filter(|(_, n)| !is_identifier(n)) {
        p.push(format!(
            "{kind}: `{name}` is not an identifier (a letter or `_`, then letters, digits or `_`)"
        ));
    }
}

/// `[A-Za-z_][A-Za-z0-9_]*`.
pub(crate) fn is_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn on_step(value: f64, min: f64, step: f64) -> bool {
    let k = (value - min) / step;
    (k - k.round()).abs() < 1e-9 * k.abs().max(1.0)
}

pub(crate) fn parameter(name: &str, param: &ParameterSpec, p: &mut Vec<String>) {
    parameter_within(name, param, None, p);
}

/// `parameter`, for one a `search:` entry may have narrowed inside its control schema's
/// `schema` bounds (`spec.live_bounds`). Its `default` is the schema's, which the decision
/// cannot change, so it is checked against those bounds and not against the narrowed range
/// or step: a narrowing may leave the default out.
fn parameter_within(
    name: &str,
    param: &ParameterSpec,
    schema: Option<(f64, f64)>,
    p: &mut Vec<String>,
) {
    let at = format!("parameters.{name}");
    match param {
        ParameterSpec::Number {
            min,
            max,
            step,
            default,
            max_step,
        } => {
            if ![*min, *max, *default].iter().all(|v| v.is_finite()) {
                p.push(format!("{at}: min, max and default must be finite numbers"));
                return;
            }
            let narrowed = narrowed_default(&at, *default, schema, p);
            bounds(&at, *min, *max, narrowed, p);
            if let Some(s) = step {
                step_ok(&at, (*min, *max, narrowed), *s, p);
            }
            if let Some(m) = max_step {
                max_step_ok(&at, *m, max - min, p);
            }
        }
        ParameterSpec::Int {
            min,
            max,
            default,
            max_step,
        } => {
            let narrowed = narrowed_default(&at, *default as f64, schema, p);
            bounds(&at, *min as f64, *max as f64, narrowed, p);
            if let Some(m) = max_step {
                max_step_ok(&at, *m as f64, *max as f64 - *min as f64, p);
            }
        }
        ParameterSpec::Bool { .. } => {}
        ParameterSpec::Enum { values, default } => {
            if !values.contains(default) {
                p.push(format!(
                    "{at}.default `{default}` is not one of values {values:?}"
                ));
            }
        }
    }
}

/// The default to check against the parameter's own bounds and step: itself, unless a
/// control schema's bounds hold it, when it is checked against those here instead (`None`).
fn narrowed_default(
    at: &str,
    default: f64,
    schema: Option<(f64, f64)>,
    p: &mut Vec<String>,
) -> Option<f64> {
    let Some((lo, hi)) = schema else {
        return Some(default);
    };
    if !(lo <= default && default <= hi) {
        p.push(format!(
            "{at}.default {default} is outside the control schema's bounds"
        ));
    }
    None
}

/// A number parameter's `step`: a finite number above 0, within [`MAX_LEVELS`] levels, and
/// landing on the default when there is one to check (a narrowed parameter's is the schema's).
fn step_ok(at: &str, (min, max, default): (f64, f64, Option<f64>), s: f64, p: &mut Vec<String>) {
    let count = stepped_count(min, max, s);
    if !(s > 0.0 && s.is_finite()) {
        p.push(format!("{at}.step must be a finite number > 0"));
    } else if !(count <= MAX_LEVELS as f64) {
        p.push(format!(
            "{at}.step {s} makes {count} levels from {min} to {max}, over the limit of \
             {MAX_LEVELS}"
        ));
    } else if let Some(default) = default
        && !on_step(default, min, s)
    {
        p.push(format!(
            "{at}.default {default} is not on step {s} from min {min}"
        ));
    }
}

/// `min <= max`, and the default inside them when there is one to check.
fn bounds(at: &str, min: f64, max: f64, default: Option<f64>, p: &mut Vec<String>) {
    if min > max {
        p.push(format!("{at}: min {min} is above max {max}"));
    } else if let Some(default) = default
        && (default < min || default > max)
    {
        p.push(format!(
            "{at}.default {default} is outside bounds [{min}, {max}]"
        ));
    }
}

fn max_step_ok(at: &str, max_step: f64, span: f64, p: &mut Vec<String>) {
    if !(max_step > 0.0) {
        p.push(format!("{at}.max_step must be > 0, got {max_step}"));
    } else if max_step > span {
        p.push(format!(
            "{at}.max_step {max_step} exceeds the span max - min = {span}"
        ));
    }
}

fn causal_edge(spec: &DecisionSpec, name: &str, e: &CausalEdgeSpec, p: &mut Vec<String>) {
    let at = format!("causal.{name}");
    match (&e.driver, &e.action) {
        (Some(_), Some(_)) | (None, None) => {
            p.push(format!("{at}: needs exactly one of driver / action"));
        }
        (Some(d), None) => {
            driver(spec, &at, d, p);
            if e.lag < 1 {
                p.push(format!("{at}.lag must be at least 1 for a driver edge"));
            }
        }
        // A parameter or an action field the policies set, known only at run time: one no
        // policy sets is a module error at its step (`step::checks::edge_actions`).
        (None, Some(_)) => {}
    }
    if !spec.inputs.contains_key(&e.affects) {
        p.push(format!("{at}.affects `{}` is not an input", e.affects));
    }
    edge_shape(&at, e, p);
    across(spec, &at, e, p);
    source_keys(&at, e, p);
    coefficient(&at, e, p);
}

/// `carryover`, `shape` and `at`: which edges take them.
fn edge_shape(at: &str, e: &CausalEdgeSpec, p: &mut Vec<String>) {
    // A driver edge's `shape` / `at` scale its multiply factor (ruling R28); adstock
    // (`carryover`) is an action's alone.
    if e.action.is_none() && e.carryover.is_some() {
        p.push(format!("{at}: carryover is only valid with action"));
    }
    if e.action.is_none()
        && e.effective_form() != EdgeForm::Multiply
        && (e.shape.is_some() || e.at.is_some())
    {
        p.push(format!(
            "{at}: shape and at need form: multiply on a driver edge"
        ));
    }
    if e.action.is_some()
        && e.effective_form() == EdgeForm::Add
        && (e.shape.is_some() || e.at.is_some())
    {
        p.push(format!(
            "{at}: shape and at scale a multiply edge; form: add takes neither"
        ));
    }
    if e.at.is_some_and(|a| !(a > 0.0 && a.is_finite())) {
        p.push(format!("{at}.at must be a finite number > 0"));
    }
}

/// An assumed edge's coefficient, and a range's order.
fn coefficient(at: &str, e: &CausalEdgeSpec, p: &mut Vec<String>) {
    let finite = match &e.coefficient {
        Some(RangeSpec::Fixed(c)) => c.is_finite(),
        Some(RangeSpec::Range { low, likely, high }) => {
            [low, likely, high].iter().all(|v| v.is_finite())
        }
        None => true,
    };
    if !finite {
        p.push(format!(
            "{at}.coefficient must be finite numbers (no .inf or .nan)"
        ));
        return;
    }
    match &e.coefficient {
        None if e.source == super::EdgeSource::Assumed => {
            p.push(format!("{at}: an assumed edge needs a coefficient"));
        }
        Some(RangeSpec::Range { low, likely, high }) if !(low <= likely && likely <= high) => {
            p.push(format!(
                "{at}.coefficient must satisfy low <= likely <= high, got {low}, {likely}, {high}"
            ));
        }
        _ => {}
    }
}

/// What each `source` reads its coefficient from, and so which keys it needs or refuses:
/// a key that would be silently ignored is refused.
fn source_keys(at: &str, e: &CausalEdgeSpec, p: &mut Vec<String>) {
    use super::EdgeSource::{Assumed, Fitted, Measured};
    let needs = |key: &str, v: bool, p: &mut Vec<String>| {
        if !v {
            p.push(format!("{at}: a {:?} edge needs `{key}`", e.source).to_lowercase());
        }
    };
    let refuses = |key: &str, v: bool, why: &str, p: &mut Vec<String>| {
        if v {
            p.push(format!("{at}: `{key}` {why}"));
        }
    };
    match e.source {
        Assumed => {
            for (key, v) in [
                ("driver_measure", e.driver_measure.is_some()),
                ("time_dimension", e.time_dimension.is_some()),
                ("lookback", e.lookback.is_some()),
            ] {
                refuses(key, v, "is read only by a fitted or measured edge", p);
            }
        }
        Fitted | Measured => {
            needs("measure", e.measure.is_some(), p);
            needs("driver_measure", e.driver_measure.is_some(), p);
            let why = "is not read: the coefficient comes from the semantic model";
            refuses("coefficient", e.coefficient.is_some(), why, p);
        }
    }
    if e.source == Fitted {
        needs("time_dimension", e.time_dimension.is_some(), p);
        match e.lookback {
            Some(0) => p.push(format!("{at}.lookback must be > 0")),
            // The same bound as an input's (ruling B12′): no read is sized by a huge one.
            Some(n) if n > crate::file::MAX_LOOKBACK => p.push(format!(
                "{at}.lookback: {n} steps is over the limit of {}",
                crate::file::MAX_LOOKBACK
            )),
            _ => {}
        }
    }
    if e.source == Measured {
        // An add edge reads an experiment's per-unit slope as its coefficient; a multiply
        // edge reads a lift per unit (a `log-linear` driver edge) as its uplift at `at`,
        // so it needs one.
        if e.effective_form() == EdgeForm::Multiply && !e.at.is_some_and(|a| a > 0.0) {
            p.push(format!(
                "{at}: a measured multiply edge needs `at` > 0: the driver level its uplift is read at"
            ));
        }
        let fitted_only = "is read only by a fitted edge";
        refuses("time_dimension", e.time_dimension.is_some(), fitted_only, p);
        refuses("lookback", e.lookback.is_some(), fitted_only, p);
        refuses("fit_only_when", e.fit_only_when.is_some(), fitted_only, p);
    }
}

/// `across:` names a group attribute; it is assumed-only (fitting on a group-summed history
/// is not built), and a per-entity search would read a contribution that depends on the
/// group's other levels, so the two are refused together.
fn across(spec: &DecisionSpec, at: &str, e: &CausalEdgeSpec, p: &mut Vec<String>) {
    let Some(a) = &e.across else {
        return;
    };
    if a.group_by.trim().is_empty() {
        p.push(format!("{at}.across.group_by must name an attribute"));
    }
    if e.source != super::EdgeSource::Assumed {
        p.push(format!(
            "{at}.across: a group edge must be source: assumed (fitting on a group-summed history is not supported yet)"
        ));
    }
    if !spec.per_entity.is_empty() {
        p.push(format!(
            "{at}.across: a per_entity search cannot run beside a group edge (an entity's contribution depends on its group's levels); search those parameters globally"
        ));
    }
}

fn driver(spec: &DecisionSpec, at: &str, d: &str, p: &mut Vec<String>) {
    let ok = match d.split_once('.') {
        Some(("outputs", o)) => spec.outputs.iter().any(|x| x == o),
        Some(("state", s)) => spec.state.contains_key(s),
        _ => false,
    };
    if !ok {
        p.push(format!(
            "{at}.driver `{d}` must be outputs.<output> or state.<state> that exists"
        ));
    }
}

fn goal_and_expressions(spec: &DecisionSpec, p: &mut Vec<String>) {
    match (&spec.goal.maximize, &spec.goal.minimize) {
        (Some(g), None) => goal_side("goal.maximize", g, spec, p),
        (None, Some(g)) => goal_side("goal.minimize", g, spec, p),
        _ => p.push("goal needs exactly one of maximize / minimize".into()),
    }
    for (name, m) in &spec.metrics {
        match m {
            MetricSpec::Measure(m) => measure_name(name, &m.measure, p),
            m => parses(&format!("metrics.{name}"), m.expression().unwrap_or(""), p),
        }
    }
    for (i, c) in spec.constraints.iter().enumerate() {
        constraint(&format!("constraints[{i}]"), c, spec, p);
    }
}

/// A goal reads `pNN(m)` / `mean(m)` of declared metrics only: what the run compiles
/// (`oxy_decision::goal`), checked here so a typo is a compile problem, not a failed run.
fn goal_side(at: &str, src: &str, spec: &DecisionSpec, p: &mut Vec<String>) {
    match expr::parse(src) {
        Ok(e) => goal_reads(at, &e, spec, p),
        Err(e) => p.push(format!("{at}: {e}")),
    }
}

/// A constraint is one inequality between two goal-language sides.
fn constraint(at: &str, src: &str, spec: &DecisionSpec, p: &mut Vec<String>) {
    use expr::{CmpOp, Expr};
    match expr::parse(src) {
        Err(e) => p.push(format!("{at}: {e}")),
        Ok(Expr::Cmp(CmpOp::Eq | CmpOp::Ne, ..)) => p.push(format!(
            "{at}: equality constraints are refused: a quantile never meets them exactly"
        )),
        Ok(Expr::Cmp(_, l, r)) => {
            goal_reads(at, &l, spec, p);
            goal_reads(at, &r, spec, p);
        }
        Ok(_) => p.push(format!(
            "{at}: a constraint is one comparison (<, <=, >, >=)"
        )),
    }
}

fn goal_reads(at: &str, e: &expr::Expr, spec: &DecisionSpec, p: &mut Vec<String>) {
    let mut next = 0;
    let compiled = expr::compile(e, expr::CallSet::Goal, &mut |_| {
        next += 1;
        Some(next - 1)
    });
    match compiled {
        Err(e) => p.push(format!("{at}: {e}")),
        Ok(c) => {
            for call in c.goal_calls() {
                if !spec.metrics.contains_key(&call.metric) {
                    p.push(format!("{at}: unknown metric `{}`", call.metric));
                }
            }
        }
    }
}

/// A `measure:` metric names `view.measure`; the semantic model checks the rest at run time.
fn measure_name(metric: &str, measure: &str, p: &mut Vec<String>) {
    let ok = measure
        .split_once('.')
        .is_some_and(|(v, m)| !v.is_empty() && !m.is_empty() && !m.contains('.'));
    if !ok {
        p.push(format!(
            "metrics.{metric}: measure `{measure}` must be a view.measure name"
        ));
    }
}

fn parses(at: &str, src: &str, p: &mut Vec<String>) {
    if let Err(e) = expr::parse(src) {
        p.push(format!("{at}: {e}"));
    }
}
