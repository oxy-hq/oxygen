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
    /// The test's p-value Holm-adjusted over its family, beside the raw one in
    /// `inference`: set by [`adjust_holm`], `None` when untested or in no family.
    pub p_adjusted: Option<f64>,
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
                p_adjusted: None,
            })
        })
        .collect()
}

/// Holm's step-down adjustment of `p`, in `p`'s order: the `i`-th smallest (from 0) times
/// `m − i`, raised to the running maximum so the adjusted values keep the raw ones' order,
/// and capped at 1. It holds the family-wise error rate at any level without assuming the
/// tests independent, which a run's tests are not: they share the baseline and the
/// scenarios.
pub fn holm(p: &[f64]) -> Vec<f64> {
    let m = p.len();
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_by(|&a, &b| p[a].total_cmp(&p[b]));
    let mut out = vec![0.0; m];
    let mut running = 0.0_f64;
    for (rank, &i) in order.iter().enumerate() {
        running = running.max(((m - rank) as f64 * p[i]).min(1.0));
        out[i] = running;
    }
    out
}

/// Sets each of `diffs`' [`MetricDiff::p_adjusted`] to its p-value Holm-adjusted over the
/// tested ones among them (one family); a withheld test gets `None`.
pub fn adjust_holm<'d>(diffs: impl IntoIterator<Item = &'d mut MetricDiff>) {
    let mut tested: Vec<(&mut MetricDiff, f64)> = vec![];
    for d in diffs {
        match &d.inference {
            Inference::Tested(t) => {
                let p = t.p_value;
                tested.push((d, p));
            }
            Inference::Withheld(_) => d.p_adjusted = None,
        }
    }
    let p: Vec<f64> = tested.iter().map(|t| t.1).collect();
    for ((d, _), adjusted) in tested.into_iter().zip(holm(&p)) {
        d.p_adjusted = Some(adjusted);
    }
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
