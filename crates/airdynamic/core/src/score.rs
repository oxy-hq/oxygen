//! Scoring rules over interval observations (design §8.3, L3).
//!
//! Every rule reduces to its textbook form when `l = u`. Each function checks its own
//! lengths (`Shape`), each observation for `lo > hi`, a NaN bound or an infinite point, and
//! each distribution row with the validator's check (`InvalidRow` naming the first bad row).
//! Matrix outputs are row-major.

use oxy_airdynamic_wire::codes::CoverState;
use oxy_airdynamic_wire::hash::unit_uniform;

use crate::dist::{Dists, Intervals, check_rows};
use crate::error::{KResult, KernelError, check_len};
use crate::normal::norm_ppf;

const PIT_CLIP: f64 = 1e-6;
const INFORMATIVE_BELOW: f64 = 0.98;

/// Row count of `obs`, after checking its two columns agree and every row is well formed.
fn check_obs(obs: &Intervals) -> KResult<usize> {
    let n = obs.lo.len();
    check_len("obs.hi", n, obs.hi.len())?;
    for (row, (&l, &u)) in obs.lo.iter().zip(obs.hi).enumerate() {
        if l.is_nan() || u.is_nan() {
            return Err(KernelError::InvalidRow {
                row,
                reason: "NaN observation bound",
            });
        }
        if l > u {
            return Err(KernelError::InvalidRow {
                row,
                reason: "obs lo above hi",
            });
        }
        if l == f64::INFINITY || u == f64::NEG_INFINITY {
            return Err(KernelError::InvalidRow {
                row,
                reason: "observation is an infinite point",
            });
        }
    }
    Ok(n)
}

/// Row count shared by `d` and `obs`, after checking every distribution row.
fn check_pair(d: &Dists, obs: &Intervals) -> KResult<usize> {
    let n = check_rows(d)?;
    let m = check_obs(obs)?;
    check_len("obs", n, m)?;
    Ok(n)
}

/// The smallest error consistent with the data, `obs − forecast`: 0 inside `[l, u]`.
fn residual_of(q: f64, l: f64, u: f64) -> f64 {
    if q < l {
        l - q
    } else if q > u {
        u - q
    } else {
        0.0
    }
}

/// Interval residual of a point forecast per row. A NaN point is `InvalidRow`.
pub fn interval_residual(point: &[f64], obs: &Intervals) -> KResult<Vec<f64>> {
    let n = check_obs(obs)?;
    check_len("point", n, point.len())?;
    if let Some(row) = point.iter().position(|q| q.is_nan()) {
        return Err(KernelError::InvalidRow {
            row,
            reason: "NaN point forecast",
        });
    }
    Ok(point
        .iter()
        .zip(obs.lo.iter().zip(obs.hi))
        .map(|(&q, (&l, &u))| residual_of(q, l, u))
        .collect())
}

/// Randomized PIT: `u` in `[1e-6, 1−1e-6]`, its normal score `z`, and the informative flag.
#[derive(Debug, Clone)]
pub struct PitOut {
    pub u: Vec<f64>,
    pub z: Vec<f64>,
    pub informative: Vec<bool>,
}

/// `p = F(l⁻) + U(σ)(F(u) − F(l⁻))` per row, clipped; `seeds` has one `σ` per row.
pub fn pit(d: &Dists, obs: &Intervals, seeds: &[u64]) -> KResult<PitOut> {
    let n = check_pair(d, obs)?;
    check_len("seeds", n, seeds.len())?;
    let mut out = PitOut {
        u: Vec::with_capacity(n),
        z: Vec::with_capacity(n),
        informative: Vec::with_capacity(n),
    };
    for (i, &seed) in seeds.iter().enumerate() {
        let f = d.row(i);
        let fl = f.cdf_left(obs.lo[i]);
        let width = f.interval_mass(obs.lo[i], obs.hi[i]);
        let p = (fl + unit_uniform(seed) * width).clamp(PIT_CLIP, 1.0 - PIT_CLIP);
        out.u.push(p);
        out.z.push(norm_ppf(p));
        out.informative.push(width < INFORMATIVE_BELOW);
    }
    Ok(out)
}

/// Coverage credits and states, `n × L` row-major (one column per central level).
#[derive(Debug, Clone)]
pub struct CoverageOut {
    pub credit: Vec<f64>,
    pub state: Vec<CoverState>,
}

/// `fl = F(l⁻)` and `width = P(l ≤ Y ≤ u)`: the band's share of the interval's mass.
fn credit_at(fl: f64, width: f64, band: (f64, f64)) -> f64 {
    if width > 0.0 {
        let overlap = ((fl + width).min(band.1) - fl.max(band.0)).max(0.0);
        // `fl + width` rounds, so the ratio can overshoot 1 by an ulp-scale amount.
        (overlap / width).min(1.0)
    } else if fl >= band.0 && fl <= band.1 {
        1.0
    } else {
        0.0
    }
}

fn state_at(l: f64, u: f64, ql: f64, qh: f64) -> CoverState {
    if l >= ql && u <= qh {
        CoverState::In
    } else if u < ql || l > qh {
        CoverState::Out
    } else {
        CoverState::Indet
    }
}

/// Coverage of each central band `[(1−c)/2, (1+c)/2]`: the deterministic credit `κ_c` and
/// the in/out/indeterminate state. Every `c` must lie in the open interval (0, 1).
pub fn coverage(d: &Dists, obs: &Intervals, central_levels: &[f64]) -> KResult<CoverageOut> {
    if central_levels.iter().any(|&c| !(c > 0.0 && c < 1.0)) {
        return Err(KernelError::Param(
            "central levels must lie in the open interval (0, 1)",
        ));
    }
    let n = check_pair(d, obs)?;
    let mut out = CoverageOut {
        credit: Vec::with_capacity(n * central_levels.len()),
        state: Vec::with_capacity(n * central_levels.len()),
    };
    for i in 0..n {
        let f = d.row(i);
        let (l, u) = (obs.lo[i], obs.hi[i]);
        let (fl, width) = (f.cdf_left(l), f.interval_mass(l, u));
        for &c in central_levels {
            let band = ((1.0 - c) / 2.0, (1.0 + c) / 2.0);
            out.credit.push(credit_at(fl, width, band));
            out.state
                .push(state_at(l, u, f.quantile(band.0), f.quantile(band.1)));
        }
    }
    Ok(out)
}

/// Interval pinball loss at each of the `K` levels, `n × K` row-major.
pub fn pinball(d: &Dists, obs: &Intervals) -> KResult<Vec<f64>> {
    let n = check_pair(d, obs)?;
    let k = d.levels.len();
    let mut out = Vec::with_capacity(n * k);
    for i in 0..n {
        let (l, u) = (obs.lo[i], obs.hi[i]);
        for (&tau, &q) in d.levels.iter().zip(&d.values[i * k..(i + 1) * k]) {
            let e = residual_of(q, l, u);
            out.push(e * (tau - if e < 0.0 { 1.0 } else { 0.0 }));
        }
    }
    Ok(out)
}

/// Log scores; `zero_mass` marks rows whose value is `−∞` (never clamped).
#[derive(Debug, Clone)]
pub struct LogScoreOut {
    pub value: Vec<f64>,
    pub zero_mass: Vec<bool>,
}

/// `ln(F(u) − F(l⁻))` for `l < u` (through [`crate::dist::Cdf::interval_mass`], so a far upper
/// tail keeps its mass); for `l = u`, `ln` of the atom's mass, else of the density.
pub fn log_score(d: &Dists, obs: &Intervals) -> KResult<LogScoreOut> {
    let n = check_pair(d, obs)?;
    let mut out = LogScoreOut {
        value: Vec::with_capacity(n),
        zero_mass: Vec::with_capacity(n),
    };
    for i in 0..n {
        let f = d.row(i);
        let (l, u) = (obs.lo[i], obs.hi[i]);
        let arg = if l < u {
            f.interval_mass(l, u)
        } else {
            let m = f.mass(l);
            if m > 0.0 { m } else { f.density(l) }
        };
        if arg > 0.0 {
            out.value.push(arg.ln());
            out.zero_mass.push(false);
        } else {
            out.value.push(f64::NEG_INFINITY);
            out.zero_mass.push(true);
        }
    }
    Ok(out)
}

/// `(p − 1[occurred])²` per row. A NaN or out-of-`[0,1]` probability is `InvalidRow`.
pub fn brier(prob: &[f64], occurred: &[bool]) -> KResult<Vec<f64>> {
    check_len("occurred", prob.len(), occurred.len())?;
    prob.iter()
        .zip(occurred)
        .enumerate()
        .map(|(row, (&p, &o))| {
            if !(0.0..=1.0).contains(&p) {
                return Err(KernelError::InvalidRow {
                    row,
                    reason: "probability outside [0, 1]",
                });
            }
            let t = if o { 1.0 } else { 0.0 };
            Ok((p - t) * (p - t))
        })
        .collect()
}

/// The Wilson score interval for `k` successes in `n` trials at normal quantile `z` (1.959964
/// for 95%), clamped to `[0, 1]`. No trials is `(0.0, 1.0)`: nothing is known.
pub fn wilson_interval(k: u64, n: u64, z: f64) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let p = k.min(n) as f64 / n as f64;
    let n = n as f64;
    let z2 = z * z;
    let denom = 1.0 + z2 / n;
    let center = (p + z2 / (2.0 * n)) / denom;
    let half = z / denom * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt();
    ((center - half).max(0.0), (center + half).min(1.0))
}
