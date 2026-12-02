//! Paired comparison against the baseline, and per-parameter sensitivity.

use crate::DecisionError;
use crate::search::Evaluated;
use oxy_simulation::race::{DEFAULT_CONFIDENCE, Inference, paired_test};
use std::collections::BTreeSet;

/// Candidate minus baseline for one metric, over the scenarios both scored.
#[derive(Clone, PartialEq, Debug)]
pub struct MetricDiff {
    pub metric: String,
    pub n_pairs: usize,
    pub mean_diff: Option<f64>,
    pub inference: Inference,
}

/// Candidate minus baseline, per metric the candidate has, over the scenarios both scored.
///
/// A difference or mean difference that overflows is [`DecisionError::NonFiniteSummary`],
/// checked before the paired test, which cannot take an infinite value.
pub fn compare(
    candidate: &Evaluated,
    baseline: &Evaluated,
) -> Result<Vec<MetricDiff>, DecisionError> {
    let metrics: BTreeSet<&String> = candidate
        .per_scenario
        .values()
        .flat_map(|m| m.keys())
        .collect();
    metrics
        .into_iter()
        .map(|metric| {
            let diffs: Vec<f64> = candidate
                .per_scenario
                .iter()
                .filter_map(|(s, c)| {
                    let b = baseline.per_scenario.get(s)?;
                    Some(c.get(metric)? - b.get(metric)?)
                })
                .collect();
            let sum = diffs.iter().sum::<f64>();
            if !sum.is_finite() || diffs.iter().any(|d| !d.is_finite()) {
                return Err(DecisionError::NonFiniteSummary {
                    metric: metric.clone(),
                    candidate: candidate.id,
                    what: "paired difference",
                });
            }
            Ok(MetricDiff {
                metric: metric.clone(),
                n_pairs: diffs.len(),
                mean_diff: (!diffs.is_empty()).then(|| sum / diffs.len() as f64),
                inference: paired_test(&diffs, DEFAULT_CONFIDENCE),
            })
        })
        .collect()
}

/// The goal value as one parameter varies, the others held at the best's levels.
///
/// Only candidates that scored every scenario count, and under successive halving most
/// parameters have few such neighbours of the best (often none but the best itself), so
/// `points` is commonly short.
#[derive(Clone, PartialEq, Debug)]
pub struct ParameterSensitivity {
    pub parameter: String,
    pub points: Vec<(f64, f64)>,
    /// Highest minus lowest goal over `points`; `None` with fewer than 2 points.
    pub spread: Option<f64>,
}

/// For each parameter of `best`: the full-scenario candidates equal to it on every other parameter.
pub fn parameter_sensitivity(
    best: &Evaluated,
    all: &[Evaluated],
    full: usize,
) -> Vec<ParameterSensitivity> {
    best.candidate
        .keys()
        .map(|parameter| {
            let mut points: Vec<(f64, f64)> = all
                .iter()
                .filter(|e| e.scenarios_scored == full)
                .filter(|e| {
                    best.candidate
                        .iter()
                        .all(|(k, v)| k == parameter || e.candidate.get(k) == Some(v))
                })
                .filter_map(|e| Some((*e.candidate.get(parameter)?, e.score.value?)))
                .collect();
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            points.dedup_by(|a, b| a.0 == b.0);
            let goals = points.iter().map(|p| p.1);
            let spread = (points.len() >= 2)
                .then(|| goals.clone().reduce(f64::max).zip(goals.reduce(f64::min)))
                .flatten()
                .map(|(hi, lo)| hi - lo);
            ParameterSensitivity {
                parameter: parameter.clone(),
                points,
                spread,
            }
        })
        .collect()
}

/// A candidate's goal value with an assumed edge pinned at each end of its range.
#[derive(Clone, PartialEq, Debug)]
pub struct EdgeEnds {
    pub at_low: Option<f64>,
    pub at_high: Option<f64>,
}

/// The best's and the baseline's goal value with an assumed edge pinned low and high
/// (computed by `run`). When the best is the baseline, `baseline` equals `best`.
#[derive(Clone, PartialEq, Debug)]
pub struct EdgeSensitivity {
    pub edge: String,
    pub best: EdgeEnds,
    pub baseline: EdgeEnds,
}

#[cfg(test)]
mod tests;
