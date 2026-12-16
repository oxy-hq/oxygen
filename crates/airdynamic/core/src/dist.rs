//! The predictive distribution F built from logged quantiles (design §8.2).
//!
//! One row of `K` quantiles at levels `τ_1 < … < τ_K` becomes a [`Cdf`]: piecewise-linear
//! through `(q_k, τ_k)`, a run of equal quantiles an atom, a finite support bound a linear
//! ramp to the outermost quantile (an atom when the quantile sits on the bound), and an
//! unbounded side an exponential tail. Where the tail is undefined (`K = 1`, or the two
//! outermost quantiles tie) that side's tail mass is an atom at the outermost quantile.
//!
//! The functions assume rows that passed [`crate::validate::validate`]; a NaN in a row gives
//! unspecified output.

use crate::error::{KResult, KernelError, check_len};
use crate::validate::dist_issue;

/// The interval F lives on; either end may be infinite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Support {
    pub lo: f64,
    pub hi: f64,
}

/// Borrowed batch of `n` rows of `K` quantiles (`values` is `n × K`, row-major).
#[derive(Debug, Clone, Copy)]
pub struct Dists<'a> {
    pub levels: &'a [f64],
    pub values: &'a [f64],
    pub support: Support,
}

/// Owned counterpart of [`Dists`].
#[derive(Debug, Clone)]
pub struct DistsBuf {
    pub levels: Vec<f64>,
    pub values: Vec<f64>,
    pub support: Support,
}

impl DistsBuf {
    pub fn view(&self) -> Dists<'_> {
        Dists {
            levels: &self.levels,
            values: &self.values,
            support: self.support,
        }
    }
}

/// Observation intervals `[lo, hi]`, one per row; bounds may be infinite.
#[derive(Debug, Clone, Copy)]
pub struct Intervals<'a> {
    pub lo: &'a [f64],
    pub hi: &'a [f64],
}

impl Dists<'_> {
    /// Number of rows. `Param` if the support has a NaN bound or `lo > hi`, or if `levels` is
    /// empty, not strictly increasing, or not inside (0, 1); `Shape` if `values.len()` is not a
    /// multiple of `K`.
    pub fn n(&self) -> KResult<usize> {
        let Support { lo, hi } = self.support;
        if lo.is_nan() || hi.is_nan() || lo > hi {
            return Err(KernelError::Param("support needs lo <= hi, and no NaN"));
        }
        let k = self.levels.len();
        if k == 0 {
            return Err(KernelError::Param("levels must not be empty"));
        }
        if !self.levels.iter().all(|&t| t > 0.0 && t < 1.0) {
            return Err(KernelError::Param("levels must lie in (0, 1)"));
        }
        if !self.levels.windows(2).all(|w| w[0] < w[1]) {
            return Err(KernelError::Param("levels must be strictly increasing"));
        }
        check_len(
            "values (a multiple of the level count)",
            self.values.len().div_ceil(k) * k,
            self.values.len(),
        )?;
        Ok(self.values.len() / k)
    }

    /// The distribution of row `i`. Panics if `i` is out of range (call [`Dists::n`] first).
    pub fn row(&self, i: usize) -> Cdf {
        let k = self.levels.len();
        Cdf::build(self.levels, &self.values[i * k..(i + 1) * k], self.support)
    }
}

/// An exponential tail: `tau` is the mass beyond `q`, `beta` the decay length.
#[derive(Debug, Clone, Copy)]
struct Tail {
    q: f64,
    tau: f64,
    beta: f64,
}

impl Tail {
    /// The mass beyond `y` on this tail's side, `τ·e^{−|y − q|/β}`.
    fn beyond(self, y: f64) -> f64 {
        self.tau * (-(y - self.q).abs() / self.beta).exp()
    }

    /// The tail's density at `y`. Always finite.
    fn density(self, y: f64) -> f64 {
        finite_or_zero(self.beyond(y) / self.beta)
    }

    /// The signed offset from `q`, toward the body, at which the mass beyond is `m` (`m ≤ τ`).
    fn offset_for(self, m: f64) -> f64 {
        self.beta * (m / self.tau).ln()
    }
}

/// `(q_b − q_a) / ln(t_b / t_a)` if it is a usable decay length.
fn decay(qa: f64, qb: f64, ta: f64, tb: f64) -> Option<f64> {
    let beta = (qb - qa) / (tb / ta).ln();
    (beta.is_finite() && beta > 0.0).then_some(beta)
}

/// The lower exponential tail, when the support is unbounded below and it is defined.
fn lower_tail(levels: &[f64], row: &[f64], support: Support) -> Option<Tail> {
    if support.lo.is_finite() || row.len() < 2 {
        return None;
    }
    decay(row[0], row[1], levels[0], levels[1]).map(|beta| Tail {
        q: row[0],
        tau: levels[0],
        beta,
    })
}

/// The upper exponential tail, when the support is unbounded above and it is defined.
fn upper_tail(levels: &[f64], row: &[f64], support: Support) -> Option<Tail> {
    let k = row.len();
    if support.hi.is_finite() || k < 2 {
        return None;
    }
    let (ta, tb) = (1.0 - levels[k - 2], 1.0 - levels[k - 1]);
    decay(row[k - 2], row[k - 1], tb, ta).map(|beta| Tail {
        q: row[k - 1],
        tau: tb,
        beta,
    })
}

fn lerp(a: (f64, f64), b: (f64, f64), y: f64) -> f64 {
    a.1 + (b.1 - a.1) * ((y - a.0) / (b.0 - a.0))
}

/// `(x, F)` with `x` non-decreasing; a repeated `x` is a jump. Covers everything but the tails.
#[derive(Debug, Clone)]
struct Knots(Vec<(f64, f64)>);

impl Knots {
    /// Appends `(x, f)`, keeping `x` monotone so F stays total on a row that escapes its floor.
    fn push(&mut self, x: f64, f: f64) {
        let x = self.0.last().map_or(x, |&(px, _)| px.max(x));
        self.0.push((x, f));
    }

    fn cdf(&self, y: f64) -> f64 {
        let k = &self.0;
        let c = k.partition_point(|&(x, _)| x <= y);
        match (c, k.get(c)) {
            (0, _) => 0.0,
            (_, None) => k[c - 1].1,
            (_, Some(&next)) => lerp(k[c - 1], next, y),
        }
    }

    fn cdf_left(&self, y: f64) -> f64 {
        let k = &self.0;
        let i = k.partition_point(|&(x, _)| x < y);
        match (i, k.get(i)) {
            (0, _) => 0.0,
            (_, None) => k[i - 1].1,
            (_, Some(&next)) if next.0 <= y => next.1,
            (_, Some(&next)) => lerp(k[i - 1], next, y),
        }
    }

    fn mass(&self, y: f64) -> f64 {
        let k = &self.0;
        let a = k.partition_point(|&(x, _)| x < y);
        let b = k.partition_point(|&(x, _)| x <= y);
        if b > a { k[b - 1].1 - k[a].1 } else { 0.0 }
    }

    /// The slope of the segment to the right of `y`; at the last knot, the slope of the
    /// last segment (F ramps into it); 0 outside the knots.
    fn density(&self, y: f64) -> f64 {
        let k = &self.0;
        let c = k.partition_point(|&(x, _)| x <= y);
        let seg = match (c, k.get(c)) {
            (0, _) => return 0.0,
            (_, Some(&next)) => (k[c - 1], next),
            (_, None) if c >= 2 && k[c - 1].0 == y => (k[c - 2], k[c - 1]),
            _ => return 0.0,
        };
        finite_or_zero((seg.1.1 - seg.0.1) / (seg.1.0 - seg.0.0))
    }

    /// The generalised inverse on the knots; `top` when `p` is above the last knot.
    fn quantile(&self, p: f64, top: f64) -> f64 {
        let k = &self.0;
        let j = k.partition_point(|&(_, f)| f < p);
        match (j, k.get(j)) {
            (_, None) => top,
            (0, Some(&(x, _))) => x,
            (_, Some(&(x1, f1))) => {
                let (x0, f0) = k[j - 1];
                if x1 <= x0 || p >= f1 {
                    x1
                } else {
                    (x0 + (p - f0) / (f1 - f0) * (x1 - x0)).clamp(x0, x1)
                }
            }
        }
    }
}

/// F for one row.
#[derive(Debug, Clone)]
pub struct Cdf {
    knots: Knots,
    lower: Option<Tail>,
    upper: Option<Tail>,
    support: Support,
}

impl Cdf {
    fn build(levels: &[f64], row: &[f64], support: Support) -> Self {
        let k = row.len();
        let lower = lower_tail(levels, row, support);
        let upper = upper_tail(levels, row, support);
        let mut knots = Knots(Vec::with_capacity(k + 2));
        if support.lo.is_finite() {
            knots.push(support.lo, 0.0);
        } else if lower.is_none() {
            knots.push(row[0], 0.0);
        }
        for (&q, &t) in row.iter().zip(levels) {
            knots.push(q, t);
        }
        if support.hi.is_finite() {
            knots.push(support.hi, 1.0);
        } else if upper.is_none() {
            knots.push(row[k - 1], 1.0);
        }
        Self {
            knots,
            lower,
            upper,
            support,
        }
    }

    /// The upper tail, if `y` lies strictly beyond its `q_K`.
    fn upper_past(&self, y: f64) -> Option<Tail> {
        self.upper.filter(|t| y > t.q)
    }

    /// `F(y) = P(Y ≤ y)`.
    pub fn cdf(&self, y: f64) -> f64 {
        if let Some(t) = self.lower.filter(|t| y < t.q) {
            return t.beyond(y);
        }
        match self.upper_past(y) {
            Some(t) => 1.0 - t.beyond(y),
            None => self.knots.cdf(y),
        }
    }

    /// `F(y⁻) = P(Y < y)`.
    pub fn cdf_left(&self, y: f64) -> f64 {
        if let Some(t) = self.lower.filter(|t| y <= t.q) {
            return t.beyond(y);
        }
        match self.upper_past(y) {
            Some(t) => 1.0 - t.beyond(y),
            None => self.knots.cdf_left(y),
        }
    }

    /// `1 − F(y) = P(Y > y)`. In the upper tail it is the tail mass itself, so it keeps
    /// precision where `1 − F` would round to 0.
    pub fn sf(&self, y: f64) -> f64 {
        self.upper_past(y)
            .map_or_else(|| 1.0 - self.cdf(y), |t| t.beyond(y))
    }

    /// `1 − F(y⁻) = P(Y ≥ y)`, exact in the upper tail as [`Cdf::sf`].
    pub fn sf_left(&self, y: f64) -> f64 {
        self.upper_past(y)
            .map_or_else(|| 1.0 - self.cdf_left(y), |t| t.beyond(y))
    }

    /// `P(l ≤ Y ≤ u) = F(u) − F(l⁻)`, in `[0, 1]` and never negative. Past `q_K` on a tailed
    /// upper side it is computed as `sf_left(l) − sf(u)`, so a far interval keeps its mass
    /// instead of cancelling to 0; across `q_K` it is the knots' part plus the tail's
    /// (`straddle_mass`), so `1 − tail` rounding cannot take it below 0.
    pub fn interval_mass(&self, l: f64, u: f64) -> f64 {
        let m = match self.upper {
            Some(t) if l > t.q => self.sf_left(l) - self.sf(u),
            Some(t) if u > t.q => straddle_mass(self, t, l, u),
            _ => self.cdf(u) - self.cdf_left(l),
        };
        m.max(0.0).min(1.0)
    }

    /// The probability mass sitting exactly at `y` (0 off an atom).
    pub fn mass(&self, y: f64) -> f64 {
        self.knots.mass(y)
    }

    /// The density at `y`: inside a tail its derivative, at a knot the slope of the segment to
    /// the right, 0 outside the support. Atoms have no density (use [`Cdf::mass`]). Always finite.
    pub fn density(&self, y: f64) -> f64 {
        if self.mass(y) > 0.0 {
            return 0.0;
        }
        if let Some(t) = self.lower.filter(|t| y < t.q) {
            return t.density(y);
        }
        match self.upper.filter(|t| y >= t.q) {
            Some(t) => t.density(y),
            None => self.knots.density(y),
        }
    }

    /// The generalised inverse `inf{y : F(y) ≥ p}`. `p ≤ 0` gives `support.lo`, `p ≥ 1`
    /// gives `support.hi` (either may be infinite).
    pub fn quantile(&self, p: f64) -> f64 {
        if p <= 0.0 {
            return self.support.lo;
        }
        if p >= 1.0 {
            return self.support.hi;
        }
        if let Some(t) = self.lower.filter(|t| p <= t.tau) {
            return t.q + t.offset_for(p);
        }
        if let Some(t) = self.upper.filter(|t| p > 1.0 - t.tau) {
            return t.q - t.offset_for(1.0 - p);
        }
        let top = self.upper.map_or(self.support.hi, |t| t.q);
        self.knots.quantile(p, top)
    }
}

/// `P(l ≤ Y ≤ u)` for `l ≤ q_K < u` on a tailed upper side: the knots' part up to `q_K`
/// (atom at `q_K` included) plus the tail's part from `q_K` to `u`. Each is non-negative;
/// `exp_m1` keeps the tail's mass when `u − q_K` is tiny.
fn straddle_mass(f: &Cdf, t: Tail, l: f64, u: f64) -> f64 {
    let interior = (f.knots.cdf(t.q) - f.cdf_left(l)).max(0.0);
    interior - t.tau * (-(u - t.q) / t.beta).exp_m1()
}

fn finite_or_zero(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

/// [`Dists::n`], then every row through the validator's distribution check: the first bad
/// row is `InvalidRow`. Scoring kernels call this so a bad row is refused, never scored.
pub(crate) fn check_rows(d: &Dists) -> KResult<usize> {
    let n = d.n()?;
    let k = d.levels.len();
    for (row, q) in d.values.chunks_exact(k).enumerate() {
        if let Some(code) = dist_issue(q, d.support.lo, d.support.hi) {
            return Err(KernelError::InvalidRow {
                row,
                reason: code.reason(),
            });
        }
    }
    Ok(n)
}

/// Quantiles of every row at `probs`: `n × probs.len()`, row-major. A probability outside the
/// open interval (0, 1), NaN included, is a `Param` error, so no infinite bound is emitted.
/// A bad row is `InvalidRow`.
pub fn quantile_at(d: &Dists, probs: &[f64]) -> KResult<Vec<f64>> {
    let n = check_rows(d)?;
    if probs.iter().any(|&p| !(p > 0.0 && p < 1.0)) {
        return Err(KernelError::Param(
            "probs must lie in the open interval (0, 1)",
        ));
    }
    let mut out = Vec::with_capacity(n * probs.len());
    for i in 0..n {
        let f = d.row(i);
        out.extend(probs.iter().map(|&p| f.quantile(p)));
    }
    Ok(out)
}

/// `1 − F(threshold)` per row, one threshold per row, through [`Cdf::sf`] so a far upper tail
/// keeps its mass. A bad row or a NaN threshold is `InvalidRow`.
pub fn exceed_prob(d: &Dists, thresholds: &[f64]) -> KResult<Vec<f64>> {
    let n = check_rows(d)?;
    check_len("thresholds", n, thresholds.len())?;
    if let Some(row) = thresholds.iter().position(|t| t.is_nan()) {
        return Err(KernelError::InvalidRow {
            row,
            reason: "NaN threshold",
        });
    }
    Ok(thresholds
        .iter()
        .enumerate()
        .map(|(i, &t)| d.row(i).sf(t))
        .collect())
}
