//! The levels each parameter is searched over, and the candidates they make.

use std::collections::{BTreeMap, BTreeSet};

use crate::Rng;
use crate::spec::{DecisionSpec, ParameterSpec};

use super::Candidate;

/// Levels for a `number` without `step`, evenly spaced from `min` to `max`.
pub const DEFAULT_LEVELS: usize = 5;
/// An `int` range with at most this many values is searched at every integer.
const INT_EVERY_UP_TO: u64 = 16;
/// Levels for a wider `int` range, evenly spaced, rounded, deduplicated.
const INT_LEVELS: usize = 9;
pub use oxy_decision_wire::limits::MAX_LEVELS;
use oxy_decision_wire::limits::REL_EPS;

/// The `per_entity` parameters the search moves: those not held.
pub fn searched_per_entity(spec: &DecisionSpec) -> Vec<String> {
    (spec.per_entity.iter())
        .filter(|p| !spec.held.contains(*p))
        .cloned()
        .collect()
}

/// The parameters the shared search holds at their live values: the spec's `held`. While
/// per-entity parameters are searched (`search::per_entity`), every other parameter stays at
/// its live value (design §1, v1), so every one is held and the shared search is the
/// baseline alone. A run and the replay of its search both build their space from this.
pub fn shared_held(spec: &DecisionSpec) -> BTreeSet<String> {
    match searched_per_entity(spec).is_empty() {
        true => spec.held.clone(),
        false => spec.parameters.keys().cloned().collect(),
    }
}

/// Per parameter (in name order): its levels, ascending, its spec default and the live
/// value the levels were built around.
#[derive(Clone, Debug, PartialEq)]
pub struct ParameterSpace {
    params: Vec<(String, Vec<f64>, f64)>,
    live: Candidate,
}

impl ParameterSpace {
    /// A parameter absent from `baseline` takes its spec default as its live value.
    pub fn new(parameters: &BTreeMap<String, ParameterSpec>, baseline: &Candidate) -> Self {
        Self::with_held(parameters, &BTreeSet::new(), baseline)
    }

    /// As `new`, but a parameter in `held` has the one level its live value: the search
    /// cannot move it, whatever its bounds.
    pub fn with_held(
        parameters: &BTreeMap<String, ParameterSpec>,
        held: &BTreeSet<String>,
        baseline: &Candidate,
    ) -> Self {
        let mut live = Candidate::new();
        let params = parameters
            .iter()
            .map(|(name, spec)| {
                let default = encode_default(spec);
                let value = baseline.get(name).copied().unwrap_or(default);
                live.insert(name.clone(), value);
                let levels = match held.contains(name) {
                    true => vec![value],
                    false => levels(spec, value),
                };
                (name.clone(), levels, default)
            })
            .collect();
        Self { params, live }
    }

    /// `baseline` with every parameter it lacks set to the live value this space was
    /// built around (the spec default where that baseline lacked it too). A key that is
    /// not a parameter is dropped: it is a caller bug, asserted in debug builds.
    pub(super) fn complete(&self, baseline: &Candidate) -> Candidate {
        debug_assert!(
            baseline.keys().all(|k| self.live.contains_key(k)),
            "baseline names an unknown parameter: {baseline:?}"
        );
        self.live
            .iter()
            .map(|(name, live)| (name.clone(), baseline.get(name).copied().unwrap_or(*live)))
            .collect()
    }

    /// Empty for an unknown parameter.
    pub fn levels(&self, name: &str) -> &[f64] {
        self.params
            .iter()
            .find(|(n, ..)| n == name)
            .map_or(&[], |(_, l, _)| l.as_slice())
    }

    /// The number of candidates, saturating.
    pub fn size(&self) -> u128 {
        self.params
            .iter()
            .fold(1u128, |acc, (_, l, _)| acc.saturating_mul(l.len() as u128))
    }

    /// The spec defaults, encoded as candidates are (bool 0/1, enum index).
    pub fn defaults(&self) -> Candidate {
        self.params
            .iter()
            .map(|(n, _, d)| (n.clone(), *d))
            .collect()
    }

    /// Every candidate, the last parameter (by name) varying fastest. Materialises the
    /// whole product: call it only when `size()` is within the search budget.
    pub fn all(&self) -> Vec<Candidate> {
        let mut out = vec![Candidate::new()];
        for (name, levels, _) in &self.params {
            out = out
                .into_iter()
                .flat_map(|c| {
                    levels.iter().map(move |&v| {
                        let mut c = c.clone();
                        c.insert(name.clone(), v);
                        c
                    })
                })
                .collect();
        }
        out
    }

    /// `min(n, size)` distinct candidates, uniform over the product: each parameter's
    /// level is drawn independently and duplicates are redrawn.
    pub fn sample(&self, n: usize, rng: &mut Rng) -> Vec<Candidate> {
        self.sample_excluding(n, rng, &[])
    }

    /// As `sample`, never returning a candidate in `exclude`.
    pub(super) fn sample_excluding(
        &self,
        n: usize,
        rng: &mut Rng,
        exclude: &[Candidate],
    ) -> Vec<Candidate> {
        let excluded: BTreeSet<Vec<u64>> = exclude.iter().map(key).collect();
        let on_grid = self.all_if_small(n.saturating_add(excluded.len()));
        if let Some(all) = on_grid {
            // Asked for (nearly) everything: take the product in order, not by rejection.
            return all
                .into_iter()
                .filter(|c| !excluded.contains(&key(c)))
                .take(n)
                .collect();
        }
        let mut seen = excluded;
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let c = self.draw(rng);
            if seen.insert(key(&c)) {
                out.push(c);
            }
        }
        out
    }

    /// The whole product when `size() ≤ n` (rejection sampling would then crawl).
    fn all_if_small(&self, n: usize) -> Option<Vec<Candidate>> {
        (self.size() <= n as u128).then(|| self.all())
    }

    fn draw(&self, rng: &mut Rng) -> Candidate {
        self.params
            .iter()
            .map(|(name, levels, _)| {
                let i = ((rng.uniform() * levels.len() as f64) as usize).min(levels.len() - 1);
                (name.clone(), levels[i])
            })
            .collect()
    }
}

/// A candidate's identity: its values' bits in name order.
pub(super) fn key(c: &Candidate) -> Vec<u64> {
    c.values().map(|v| v.to_bits()).collect()
}

fn encode_default(spec: &ParameterSpec) -> f64 {
    match spec {
        ParameterSpec::Number { default, .. } => *default,
        ParameterSpec::Int { default, .. } => *default as f64,
        ParameterSpec::Bool { default } => f64::from(u8::from(*default)),
        ParameterSpec::Enum { values, default } => {
            values.iter().position(|v| v == default).unwrap_or(0) as f64
        }
    }
}

/// The levels of one parameter around its live value `live`.
fn levels(spec: &ParameterSpec, live: f64) -> Vec<f64> {
    match spec {
        ParameterSpec::Number {
            min,
            max,
            step,
            max_step,
            ..
        } => number_levels(*min, *max, *step, live, *max_step),
        ParameterSpec::Int {
            min, max, max_step, ..
        } => {
            // `abs_diff`: `max - min` overflows i64 on a span such as `i64::MIN..=i64::MAX`.
            let reach = max_step.map(|m| m as f64);
            let base = if max.abs_diff(*min) < INT_EVERY_UP_TO {
                (*min..=*max).map(|v| v as f64).collect()
            } else {
                match window(*min as f64, *max as f64, live, reach) {
                    Some((lo, hi)) => spaced(lo, hi, INT_LEVELS)
                        .into_iter()
                        .map(f64::round)
                        .collect(),
                    None => Vec::new(),
                }
            };
            within(with_live(base, live, 0.0), live, reach, 0.0)
        }
        ParameterSpec::Bool { .. } => with_live(vec![0.0, 1.0], live, 0.0),
        ParameterSpec::Enum { values, .. } => {
            with_live((0..values.len()).map(|i| i as f64).collect(), live, 0.0)
        }
    }
}

/// A stepped number keeps its step grid (cut to `max_step` of `live`); an unstepped one
/// spreads `DEFAULT_LEVELS` over its reach window, so `max_step` narrows the levels
/// rather than filtering a whole-range spread down to `live` alone.
fn number_levels(min: f64, max: f64, step: Option<f64>, live: f64, reach: Option<f64>) -> Vec<f64> {
    // Scale by the larger bound, not `max - min`, which can overflow to infinity.
    let eps = REL_EPS * min.abs().max(max.abs());
    let span = (max - min) / step.unwrap_or(1.0);
    let base = match step {
        Some(s) if s > 0.0 && span.is_finite() => stepped(min, max, s, eps),
        _ => {
            let Some((lo, hi)) = window(min, max, live, reach) else {
                return vec![live];
            };
            let mut l = spaced(lo, hi, DEFAULT_LEVELS);
            l.iter_mut()
                .filter(|v| **v != min && **v != max)
                .for_each(|v| *v = snap(*v, eps).clamp(min, max));
            l
        }
    };
    within(with_live(base, live, eps), live, reach, eps)
}

/// `[live − reach, live + reach] ∩ [min, max]`, or `[min, max]` without `reach`. `None`
/// when the intersection is empty: a live value more than `reach` outside the bounds,
/// where the clipped ends would otherwise cross and spread levels that are neither in
/// bounds nor within reach.
fn window(min: f64, max: f64, live: f64, reach: Option<f64>) -> Option<(f64, f64)> {
    let (lo, hi) = match reach {
        Some(m) => ((live - m).max(min), (live + m).min(max)),
        None => (min, max),
    };
    (lo <= hi).then_some((lo, hi))
}

/// `min, min + step, …` (computed as `min + i·step`, so no drift accumulates), plus `max`
/// when the steps do not land on it. Never more than `MAX_LEVELS`, even for a spec that
/// skipped validation.
fn stepped(min: f64, max: f64, step: f64, eps: f64) -> Vec<f64> {
    let cap = (MAX_LEVELS - 1) as f64;
    let count = ((max - min) / step + REL_EPS).floor().clamp(0.0, cap) as usize;
    let mut out: Vec<f64> = (0..=count)
        .map(|i| match i {
            0 => min,
            _ => snap(min + i as f64 * step, eps),
        })
        .filter(|v| *v <= max + eps)
        .collect();
    match out.last() {
        Some(last) if (max - last).abs() <= eps => *out.last_mut().unwrap() = max,
        _ => {
            out.truncate(MAX_LEVELS - 1);
            out.push(max);
        }
    }
    out
}

/// `n` evenly spaced values from `min` to `max` inclusive, as `min·(1 − t) + max·t`:
/// exact at both ends and finite for any finite bounds (`max - min` may not be).
fn spaced(min: f64, max: f64, n: usize) -> Vec<f64> {
    (0..n)
        .map(|i| {
            let t = i as f64 / (n - 1) as f64;
            min * (1.0 - t) + max * t
        })
        .collect()
}

/// Clean float residue: `0.0` within `eps` of zero (so `-0.3 + 3 · 0.1` is `0.0`, never
/// `5.55e-17` or `-0.0`), else rounded to 12 significant digits (`0.05 · 7` is `0.35`).
/// Returns `v` unchanged where the rounding factor would not be finite; never NaN.
fn snap(v: f64, eps: f64) -> f64 {
    if v.abs() <= eps || !v.is_finite() {
        return if v.is_finite() { 0.0 } else { v };
    }
    let digits = 12 - v.abs().log10().ceil() as i32;
    let p = 10f64.powi(digits.abs());
    let snapped = if digits >= 0 {
        (v * p).round() / p
    } else {
        (v / p).round() * p
    };
    if snapped.is_finite() && p.is_finite() {
        snapped
    } else {
        v
    }
}

/// Insert the live value (replacing any level within `eps` of it), sorted, deduplicated.
fn with_live(mut levels: Vec<f64>, live: f64, eps: f64) -> Vec<f64> {
    levels.retain(|l| (l - live).abs() > eps);
    levels.push(live);
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() <= eps);
    levels
}

/// With `max_step`, only the levels within `max_step` (and `eps`) of `live`.
fn within(levels: Vec<f64>, live: f64, max_step: Option<f64>, eps: f64) -> Vec<f64> {
    match max_step {
        Some(m) => levels
            .into_iter()
            .filter(|l| (l - live).abs() <= m + eps)
            .collect(),
        None => levels,
    }
}
