//! A backtest's result, `decision_runs.backtest` **[format]**: the then-live run's simulated
//! outputs against their actual measures, per entity and in total; with candidates, each
//! one's totals paired against the then-live run's (a counterfactual replay); and the causal
//! edges the replay leaned on, with their sources (design §4.7); and the entities it
//! skipped, each with a `reason` code and its `detail` (ruling B14, [`super::churn`]).
//!
//! The run has one scenario, so a candidate's paired comparison (`vs_baseline` on its
//! candidate row) has one pair per metric: its `mean_diff` is that difference and its
//! inference is withheld (`SinglePair`), never an interval from one draw.

use std::collections::BTreeMap;

use oxy_decision::step::Detail;
use oxy_decision::{DecisionSpec, EvaluateResult};
use serde_json::{Value, json};

use super::Plan;

/// `(simulated − actual) / actual`; `null` when the actual is 0 (or either is not finite),
/// never an infinity.
pub fn error_pct(simulated: f64, actual: f64) -> Option<f64> {
    let e = (simulated - actual) / actual;
    (actual != 0.0 && e.is_finite()).then_some(e)
}

/// Per entity, `output` summed over the window, read from one candidate's detail (one
/// scenario, so row `e` is entity `e`). `None` when the detail is short: wall time cut the
/// candidate before its last step.
///
/// With `observable` (`backtest.observable`), only the steps where the entity's actual is a
/// real reading count, so both sides are summed over the same buckets.
fn simulated(
    detail: &Detail,
    output: &str,
    entities: &[String],
    steps: usize,
    observable: Option<&BTreeMap<String, Vec<bool>>>,
) -> Option<Vec<f64>> {
    if detail.steps.len() != steps {
        return None;
    }
    let mut totals = vec![0.0; entities.len()];
    for (t, step) in detail.steps.iter().enumerate() {
        let col = step.outputs.get(output)?;
        for ((total, v), e) in totals.iter_mut().zip(col).zip(entities) {
            let counts = observable.is_none_or(|m| m.get(e).is_some_and(|m| m[t]));
            if counts {
                *total += v;
            }
        }
    }
    Some(totals)
}

/// Per compared output, per entity, a candidate's simulated totals.
type Simulated = BTreeMap<String, Vec<f64>>;

fn simulated_all(plan: &Plan, detail: &Detail) -> Option<Simulated> {
    let entities = &plan.entities;
    (plan.actuals.compare.keys())
        .map(|o| {
            Some((
                o.clone(),
                simulated(
                    detail,
                    o,
                    entities,
                    plan.grid.len,
                    plan.actuals.observable.get(o),
                )?,
            ))
        })
        .collect()
}

fn row(simulated: f64, actual: f64) -> Value {
    json!({ "simulated": simulated, "actual": actual, "error_pct": error_pct(simulated, actual) })
}

/// The then-live run against the actuals: `(per_entity, total)`.
fn against_actuals(plan: &Plan, then_live: &Simulated) -> (Value, Value) {
    let entities = &plan.entities;
    let (mut per_entity, mut total) = (Vec::new(), Vec::new());
    for (output, actual) in &plan.actuals.compare {
        let sim = &then_live[output];
        let (mut s_sum, mut a_sum) = (0.0, 0.0);
        for (e, entity) in entities.iter().enumerate() {
            let a = actual.get(entity).copied().unwrap_or(0.0);
            let mut r = row(sim[e], a);
            r["entity"] = json!(entity);
            r["output"] = json!(output);
            per_entity.push(r);
            (s_sum, a_sum) = (s_sum + sim[e], a_sum + a);
        }
        let mut r = row(s_sum, a_sum);
        r["output"] = json!(output);
        total.push(r);
    }
    (Value::Array(per_entity), Value::Array(total))
}

/// Each candidate's totals against the then-live run's, by ordinal (1.. as stored).
fn counterfactual(plan: &Plan, details: &[Detail], then: &Simulated) -> Value {
    let then_total = |o: &str| then[o].iter().sum::<f64>();
    let out = (details.iter().enumerate().skip(1))
        .map(|(ordinal, d)| {
            // Wall time cut it short: kept in its place, marked not scored.
            let Some(sim) = simulated_all(plan, d) else {
                return json!({ "candidate": ordinal, "scored": false, "total": null });
            };
            let total: Vec<Value> = (sim.iter())
                .map(|(o, v)| {
                    let (s, t) = (v.iter().sum::<f64>(), then_total(o));
                    json!({ "output": o, "simulated": s, "then_live": t, "diff": s - t })
                })
                .collect();
            json!({ "candidate": ordinal, "scored": true, "total": total })
        })
        .collect();
    Value::Array(out)
}

/// Every causal edge with its source, in declaration order: what the replay leaned on.
pub fn edges_used(spec: &DecisionSpec) -> Value {
    (spec.causal.iter())
        .map(
            |(name, e)| json!({ "edge": name, "source": format!("{:?}", e.source).to_lowercase() }),
        )
        .collect()
}

/// Per output with `backtest.observable`, how many entity-buckets of the replayed entities
/// were compared.
fn observable_counts(plan: &Plan) -> BTreeMap<String, usize> {
    (plan.actuals.observable.iter())
        .map(|(o, m)| {
            let n = (plan.entities.iter())
                .filter_map(|e| m.get(e))
                .map(|v| v.iter().filter(|x| **x).count())
                .sum();
            (o.clone(), n)
        })
        .collect()
}

/// `decision_runs.backtest` for an evaluated replay; `None` when the then-live run's detail
/// is short (a run cut by wall time: it ends `partial` and says so).
pub fn report(plan: &Plan, spec: &DecisionSpec, r: &EvaluateResult) -> Option<Value> {
    let details = r.detail.as_ref()?;
    let then_live = simulated_all(plan, details.first()?)?;
    let (per_entity, total) = against_actuals(plan, &then_live);
    Some(json!({
        "window": plan.window_json(),
        "per_entity": per_entity,
        "total": total,
        "counterfactual": counterfactual(plan, details, &then_live),
        "edges_used": edges_used(spec),
        "skipped": plan.skipped,
        "notes": {
            "forecast_view_omitted": plan.forecast_view_omitted,
            // Per observed action, the entity-steps the then-live replay used as done, not
            // as decided: 0 for one no policy sets.
            "observed_actions": oxy_decision::observed::replayed_counts(
                &plan.actuals.observed,
                &plan.entities,
                details.first()?,
            ),
            // Per output with `backtest.observable`, the entity-buckets compared.
            "observable": observable_counts(plan),
        },
    }))
}
