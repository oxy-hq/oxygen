//! An engine result as the run's rows: candidates (`decision_run_candidates`) and
//! sensitivity (`decision_runs.sensitivity`). The engine has no serde (it stays pure), so
//! the stored shapes are written out here, once.
//!
//! A candidate no scenario scored (`scenarios_scored == 0`, cut by wall time before its
//! first batch) is not stored (ruling R10): there is nothing to say about it, and a row of
//! empty summaries would read as a result.

use oxy_decision::compare::{EdgeEnds, MetricDiff};
use oxy_decision::goal::Score;
use oxy_decision::{
    CandidateResult, DecisionSpec, EvaluateResult, OptimizeResult, PerEntityResult,
};
use oxy_simulation::race::Inference;
use serde_json::{Value, json};

use super::codec::decode_candidate;
use super::store::NewCandidate;

pub(crate) fn score_json(s: &Score) -> Value {
    let violations: Vec<Value> = (s.violations.iter())
        .map(|v| {
            json!({ "constraint": v.constraint, "lhs": v.lhs, "rhs": v.rhs, "margin": v.margin })
        })
        .collect();
    json!({ "value": s.value, "feasible": s.feasible, "violations": violations })
}

/// A candidate's `score`, with its re-score on the holdout (`holdout`, `null` without one)
/// and whether that breaks a constraint the score met (`holdout_infeasible`). Both stay in
/// the `score` column, so the poll route withholds them with it (R35).
fn candidate_score(c: &CandidateResult) -> Value {
    let mut score = score_json(&c.score);
    score["holdout"] = c.holdout.as_ref().map_or(Value::Null, score_json);
    score["holdout_infeasible"] = Value::Bool(c.holdout_infeasible);
    score
}

fn inference_json(i: &Inference) -> Value {
    match i {
        Inference::Tested(t) => json!({
            "std_error": t.std_error, "t": t.t, "dof": t.dof, "p_value": t.p_value,
            "confidence": t.confidence, "interval": [t.interval.0, t.interval.1],
        }),
        Inference::Withheld(why) => json!({ "withheld": format!("{why:?}") }),
    }
}

/// A tested diff's inference carries `p_adjusted` beside `p_value`: Holm over the run's
/// family of tests, `null` for a test in no family (DE-28).
fn diff_json(d: &MetricDiff) -> Value {
    let mut inference = inference_json(&d.inference);
    if matches!(d.inference, Inference::Tested(_)) {
        inference["p_adjusted"] = json!(d.p_adjusted);
    }
    json!({
        "metric": d.metric, "n_pairs": d.n_pairs, "mean_diff": d.mean_diff,
        "inference": inference,
    })
}

/// One stored candidate, or `None` when no scenario scored it.
pub fn candidate(
    spec: &DecisionSpec,
    c: &CandidateResult,
    ordinal: i32,
    role: &str,
) -> Result<Option<NewCandidate>, String> {
    if c.scenarios_scored == 0 {
        return Ok(None);
    }
    let metrics: serde_json::Map<String, Value> = (c.metrics.iter())
        .map(|(name, m)| {
            (
                name.clone(),
                json!({ "mean": m.mean, "quantiles": m.quantiles }),
            )
        })
        .collect();
    let vs_baseline =
        (role != "baseline").then(|| Value::Array(c.vs_baseline.iter().map(diff_json).collect()));
    Ok(Some(NewCandidate {
        ordinal,
        role: role.to_string(),
        parameters: Value::Object(decode_candidate(spec, &c.candidate)?),
        scenarios_scored: c.scenarios_scored as i32,
        score: candidate_score(c),
        metrics: Value::Object(metrics),
        vs_baseline,
    }))
}

/// Every stored candidate of `list`, numbered from `first` in order, skipping the unscored.
fn numbered<'c>(
    spec: &DecisionSpec,
    list: impl IntoIterator<Item = (&'c CandidateResult, &'static str)>,
    first: i32,
) -> Result<Vec<NewCandidate>, String> {
    let mut out = Vec::new();
    for (c, role) in list {
        if let Some(row) = candidate(spec, c, first + out.len() as i32, role)? {
            out.push(row);
        }
    }
    Ok(out)
}

/// `evaluate`: the baseline (ordinal 0), then the given candidates in order.
pub fn evaluated(spec: &DecisionSpec, r: &EvaluateResult) -> Result<Vec<NewCandidate>, String> {
    let roles = (r.candidates.iter().enumerate())
        .map(|(i, c)| (c, if i == 0 { "baseline" } else { "evaluated" }));
    let mut out = Vec::new();
    for (i, (c, role)) in roles.enumerate() {
        out.extend(candidate(spec, c, i as i32, role)?);
    }
    Ok(out)
}

/// `optimize`: the baseline (ordinal 0), the top candidates best first (1..), then the
/// infeasible ones. The top ordinals match the detail rows' candidate numbers.
pub fn optimized(spec: &DecisionSpec, r: &OptimizeResult) -> Result<Vec<NewCandidate>, String> {
    let mut out: Vec<NewCandidate> = candidate(spec, &r.baseline, 0, "baseline")?
        .into_iter()
        .collect();
    out.extend(numbered(spec, r.top.iter().map(|c| (c, "top")), 1)?);
    let next = 1 + r.top.len() as i32;
    out.extend(numbered(
        spec,
        r.infeasible.iter().map(|c| (c, "infeasible")),
        next,
    )?);
    Ok(out)
}

/// Add each `fitted` / `measured` edge's `fit` (where its coefficient came from:
/// `inputs::edges`) beside it in `value.edges_used`.
pub fn annotate_edges(value: &mut Value, fits: &std::collections::BTreeMap<String, Value>) {
    let Some(used) = value.get_mut("edges_used").and_then(Value::as_array_mut) else {
        return;
    };
    for entry in used {
        let fit = (entry.get("edge").and_then(Value::as_str)).and_then(|name| fits.get(name));
        if let (Some(fit), Some(map)) = (fit, entry.as_object_mut()) {
            map.insert("fit".into(), fit.clone());
        }
    }
}

fn ends(e: &EdgeEnds) -> Value {
    json!({ "at_low": e.at_low, "at_high": e.at_high })
}

/// `optimize`'s sensitivity, parameter and edge, with the edges it used, the overrides it
/// held and, per `multiply` causal edge, the row-steps its factor was floored at 0
/// (`causal_floor_hits`, empty when none was), and the per-entity search's suggestion
/// (`per_entity`, absent without one).
pub fn sensitivity(spec: &DecisionSpec, r: &OptimizeResult) -> Value {
    let parameters: Vec<Value> = (r.parameters.iter())
        .map(|p| json!({ "parameter": p.parameter, "points": p.points, "spread": p.spread }))
        .collect();
    let edges: Vec<Value> = (r.edges.iter())
        .map(|e| json!({ "edge": e.edge, "best": ends(&e.best), "baseline": ends(&e.baseline) }))
        .collect();
    let used: Vec<Value> = (r.edges_used.iter())
        .map(|(name, source)| json!({ "edge": name, "source": format!("{source:?}").to_lowercase() }))
        .collect();
    let overridden: Vec<Value> = (r.overridden.iter())
        .map(|o| json!({ "entity": o.entity, "parameter": o.parameter, "value": o.value }))
        .collect();
    let mut out = json!({
        "parameters": parameters, "edges": edges, "edges_used": used, "overridden": overridden,
        "causal_floor_hits": r.causal_floor_hits,
    });
    if let Some(pe) = &r.per_entity {
        out["per_entity"] = per_entity_json(spec, pe);
    }
    out
}

/// The per-entity suggestion: its `rows` (one per entity and parameter, decoded as
/// candidates are), and over every entity its `score` and `metrics` (the chosen vector
/// simulated), the `predicted` score the ascent ranked by and the `additivity_gap` between
/// them (DE-19), and its holdout `vs_baseline` (aggregates, withheld from a narrowed
/// caller), with the ascent's `passes` and whether it `converged`.
fn per_entity_json(spec: &DecisionSpec, pe: &PerEntityResult) -> Value {
    let decoded = |p: &str, v: f64| {
        let one = oxy_decision::Candidate::from([(p.to_string(), v)]);
        (decode_candidate(spec, &one).ok())
            .and_then(|mut m| m.remove(p))
            .unwrap_or(Value::Null)
    };
    let rows: Vec<Value> = (pe.rows.iter())
        .map(|r| {
            json!({
                "entity": r.entity, "parameter": r.parameter,
                "live": decoded(&r.parameter, r.live),
                "suggested": decoded(&r.parameter, r.suggested),
            })
        })
        .collect();
    json!({
        "method": "coordinate_ascent",
        "rows": rows,
        "score": score_json(&pe.score),
        "metrics": metrics_json(&pe.metrics),
        "predicted": score_json(&pe.predicted),
        "additivity_gap": pe.additivity_gap,
        "vs_baseline": pe.vs_baseline.iter().map(diff_json).collect::<Vec<_>>(),
        "passes": pe.passes,
        "converged": pe.converged,
    })
}

fn metrics_json(
    m: &std::collections::BTreeMap<String, oxy_decision::metrics::MetricSummary>,
) -> Value {
    Value::Object(
        m.iter()
            .map(|(name, s)| {
                (
                    name.clone(),
                    json!({ "mean": s.mean, "quantiles": s.quantiles }),
                )
            })
            .collect(),
    )
}
