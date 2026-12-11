//! Fitting a `source: fitted` edge's coefficient from history, in the edge's own form.
//!
//! The edge is fitted as the engine will apply it, so the number means the same thing in
//! both places: the driver's history is lagged, turned into its adstock when `carryover` is
//! set, scaled by `at` and passed through `shape`, exactly as [`super::CausalGraph::apply`]
//! does each step. Each entity keeps its own level:
//!
//! - `add`: `y = μ_e + c · x` (within-entity least squares, closed form);
//! - `multiply`: `y = μ_e · (1 + c · shape(x / at))`, least squares with each `μ_e`
//!   profiled out, `c` found by a grid scan over [`C_RANGE`] then a golden-section refine.
//!
//! The standard error is the usual one for the closed form, and `2σ² / SSR''(ĉ)` for the
//! profiled one. The run samples `c` from a triangular distribution of the same mean and
//! standard deviation (`ĉ ± √6 · se`), so the result's spread carries the fit's
//! uncertainty as an assumed range carries the author's.
//!
//! **Refused, never silently 0** (design §4.4b): too few observed steps, a driver that never
//! moved within an entity, a best fit at the edge of the searched range, or `|t| < 2`. A
//! refusal fails the run up front, naming the edge.
//!
//! A fit over observational history is only as causal as the history: a driver that moved
//! because demand moved (ads switched off at a stockout) biases it. `fit_only_when` masks
//! the steps that cannot be read (out of stock), and the result names the edge `fitted`
//! so a reader knows which coefficients came from where.

use std::collections::BTreeMap;

use super::{CoefficientRange, shape_of};
use crate::spec::{CausalEdgeSpec, EdgeForm, Shape};

/// The multiply coefficient's search range: a factor of `1 + c · shape` at `at` from 0
/// (`c = −1`) to 21×. A best fit on either end says the shape or `at` does not describe the
/// history, and is refused rather than reported as the end of the range.
pub const C_RANGE: (f64, f64) = (-5.0, 20.0);

/// Fewer residual degrees of freedom than this is too little to fit.
pub const MIN_DOF: usize = 20;

/// Below this `|t|` a fit is refused as indistinguishable from zero.
pub const MIN_T: f64 = 2.0;

const GRID: usize = 500;

/// One entity's aligned history: the driver (the action or output the edge reads), what it
/// moves, and which steps may be read (`fit_only_when`; all true without one).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EdgeHistory {
    pub driver: Vec<f64>,
    pub target: Vec<f64>,
    pub observed: Vec<bool>,
}

/// A fitted coefficient and how it was earned.
#[derive(Clone, Debug, PartialEq)]
pub struct FittedEdge {
    pub coefficient: f64,
    pub std_error: f64,
    pub t: f64,
    /// Steps the fit read, over every entity.
    pub observations: usize,
    /// Entities that contributed at least one step.
    pub entities: usize,
    /// What the run samples: triangular, `ĉ ± √6 · se`.
    pub range: CoefficientRange,
}

/// Per entity, the `(signal, target)` pairs the fit reads.
type Rows = Vec<Vec<(f64, f64)>>;

/// Fit `e`'s coefficient over `histories` (keyed by entity). `Err` is the reason, without
/// the edge's name.
pub fn fit_edge(
    e: &CausalEdgeSpec,
    histories: &BTreeMap<String, EdgeHistory>,
) -> Result<FittedEdge, String> {
    let rows = rows(e, histories)?;
    let n: usize = rows.iter().map(Vec::len).sum();
    let entities = rows.len();
    let dof = n.saturating_sub(entities + 1);
    if dof < MIN_DOF {
        return Err(format!(
            "too few observed steps to fit: {n} over {entities} entities (need {} more than \
             the entity count)",
            MIN_DOF + 1
        ));
    }
    let (c, se) = match e.effective_form() {
        EdgeForm::Add => fit_add(&rows, dof)?,
        EdgeForm::Multiply => fit_multiply(&rows, dof)?,
    };
    let t = c / se;
    if !(t.abs() >= MIN_T) {
        return Err(format!(
            "the fitted coefficient {c:.4} is indistinguishable from zero (t = {t:.2}, \
             needs |t| >= {MIN_T})"
        ));
    }
    let half = 6f64.sqrt() * se;
    Ok(FittedEdge {
        coefficient: c,
        std_error: se,
        t,
        observations: n,
        entities,
        range: CoefficientRange {
            low: c - half,
            likely: c,
            high: c + half,
        },
    })
}

/// The pairs each entity contributes: the signal the engine would compute at step `t`
/// (lagged, adstocked, scaled and shaped for `multiply`), from `lag + carryover` on so the
/// adstock has warmed up, at observed steps only. Entities with none are left out.
fn rows(e: &CausalEdgeSpec, histories: &BTreeMap<String, EdgeHistory>) -> Result<Rows, String> {
    let multiply = e.effective_form() == EdgeForm::Multiply;
    let shape = e.shape.unwrap_or(Shape::Linear);
    let at = e.at.unwrap_or(1.0);
    let start = e.lag + e.carryover.unwrap_or(0);
    let r = e.carryover.map(|n| 0.05f64.powf(1.0 / n as f64));
    let signal = Signal {
        lag: e.lag,
        start,
        retain: r,
        scale: multiply.then_some((shape, at)),
    };
    let mut out = Vec::new();
    for (entity, h) in histories {
        let pairs = signal.pairs(h).map_err(|t| {
            format!(
                "entity `{entity}`'s history has a value the edge's shape is undefined at \
                 (step {t})"
            )
        })?;
        if !pairs.is_empty() {
            out.push(pairs);
        }
    }
    Ok(out)
}

/// How an edge turns a driver's history into the signal it fits on.
struct Signal {
    lag: usize,
    /// The first step fitted on: `lag + carryover`, once the adstock has warmed up.
    start: usize,
    /// The adstock's retention per step, when the edge has `carryover`.
    retain: Option<f64>,
    /// `multiply`'s shape and `at`; `None` for `add`.
    scale: Option<(Shape, f64)>,
}

impl Signal {
    /// One entity's `(signal, target)` pairs at its observed steps; `Err(t)` names the
    /// first step whose signal or target is not finite.
    fn pairs(&self, h: &EdgeHistory) -> Result<Vec<(f64, f64)>, usize> {
        let len = h.target.len().min(h.driver.len()).min(h.observed.len());
        let mut adstock = 0.0;
        let mut pairs = Vec::new();
        for t in self.lag..len {
            let raw = h.driver[t - self.lag];
            let signal = match self.retain {
                Some(r) => {
                    adstock = (1.0 - r) * raw + r * adstock;
                    adstock
                }
                None => raw,
            };
            if t < self.start || !h.observed[t] {
                continue;
            }
            let x = self
                .scale
                .map_or(signal, |(shape, at)| shape_of(shape, signal / at));
            if !x.is_finite() || !h.target[t].is_finite() {
                return Err(t);
            }
            pairs.push((x, h.target[t]));
        }
        Ok(pairs)
    }
}

fn mean(xs: impl Iterator<Item = f64>) -> f64 {
    let (s, n) = xs.fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    if n == 0 { 0.0 } else { s / n as f64 }
}

const NEVER_MOVED: &str = "the driver never moved within an entity over the history, so \
                           nothing separates its effect from each entity's level";

/// `y = μ_e + c · x`: within-entity least squares.
fn fit_add(rows: &Rows, dof: usize) -> Result<(f64, f64), String> {
    let (mut sxy, mut sxx) = (0.0, 0.0);
    let demeaned: Vec<Vec<(f64, f64)>> = (rows.iter())
        .map(|e| {
            let (mx, my) = (mean(e.iter().map(|p| p.0)), mean(e.iter().map(|p| p.1)));
            e.iter().map(|&(x, y)| (x - mx, y - my)).collect()
        })
        .collect();
    for (x, y) in demeaned.iter().flatten() {
        sxy += x * y;
        sxx += x * x;
    }
    if !(sxx > 0.0) {
        return Err(NEVER_MOVED.into());
    }
    let c = sxy / sxx;
    let ssr: f64 = (demeaned.iter().flatten())
        .map(|(x, y)| (y - c * x).powi(2))
        .sum();
    let se = (ssr / dof as f64 / sxx).sqrt();
    Ok((c, se))
}

/// The profiled residual sum of squares of `y = μ_e · (1 + c · s)` at `c`.
fn profiled_ssr(rows: &Rows, c: f64) -> f64 {
    let mut total = 0.0;
    for e in rows {
        let (mut yy, mut yg, mut gg) = (0.0, 0.0, 0.0);
        for &(s, y) in e {
            let g = 1.0 + c * s;
            yy += y * y;
            yg += y * g;
            gg += g * g;
        }
        total += if gg > 0.0 { yy - yg * yg / gg } else { yy };
    }
    total.max(0.0)
}

/// `y = μ_e · (1 + c · s)`: scan [`C_RANGE`], refine by golden section, and take the
/// standard error from the curvature of the profiled sum of squares.
fn fit_multiply(rows: &Rows, dof: usize) -> Result<(f64, f64), String> {
    let moved = rows.iter().any(|e| {
        let first = e[0].0;
        e.iter().any(|p| p.0 != first)
    });
    if !moved {
        return Err(NEVER_MOVED.into());
    }
    let (lo, hi) = C_RANGE;
    let step = (hi - lo) / GRID as f64;
    let at = |i: usize| lo + step * i as f64;
    let best = (0..=GRID)
        .map(|i| (i, profiled_ssr(rows, at(i))))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
        .unwrap_or(0);
    if best == 0 || best == GRID {
        return Err(format!(
            "the best fit lies at the edge of the searched range [{lo}, {hi}]: the edge's \
             shape or `at` does not describe the history"
        ));
    }
    let c = golden(|c| profiled_ssr(rows, c), at(best - 1), at(best + 1));
    let ssr = profiled_ssr(rows, c);
    let h = (1e-3 * c.abs()).max(1e-4);
    let curvature = (profiled_ssr(rows, c + h) - 2.0 * ssr + profiled_ssr(rows, c - h)) / (h * h);
    if !(curvature > 0.0) {
        return Err("the fit has no well-defined minimum (flat or concave there)".into());
    }
    let sigma2 = ssr / dof as f64;
    Ok((c, (2.0 * sigma2 / curvature).sqrt()))
}

/// The minimum of a unimodal `f` over `[a, b]`.
fn golden(f: impl Fn(f64) -> f64, mut a: f64, mut b: f64) -> f64 {
    let ratio = (5f64.sqrt() - 1.0) / 2.0;
    let mut x1 = b - ratio * (b - a);
    let mut x2 = a + ratio * (b - a);
    let (mut f1, mut f2) = (f(x1), f(x2));
    for _ in 0..100 {
        if (b - a).abs() < 1e-10 * (1.0 + a.abs()) {
            break;
        }
        if f1 < f2 {
            (b, x2, f2) = (x2, x1, f1);
            x1 = b - ratio * (b - a);
            f1 = f(x1);
        } else {
            (a, x1, f1) = (x1, x2, f2);
            x2 = a + ratio * (b - a);
            f2 = f(x2);
        }
    }
    (a + b) / 2.0
}

#[cfg(test)]
mod tests;
