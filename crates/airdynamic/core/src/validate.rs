//! Row validation for quantile batches and observation intervals.

use crate::dist::{Dists, Intervals, Support};
use crate::error::{IssueCode, KResult, RowIssue, check_len, row_u32};

pub(crate) fn dist_issue(row: &[f64], lo: f64, hi: f64) -> Option<IssueCode> {
    if row.iter().any(|v| v.is_nan()) {
        return Some(IssueCode::NanValue);
    }
    if row.windows(2).any(|w| w[0] > w[1]) {
        return Some(IssueCode::NonMonotoneQuantiles);
    }
    // An infinite quantile is never inside the support.
    if row.iter().any(|&v| !v.is_finite() || v < lo || v > hi) {
        return Some(IssueCode::QuantileOutsideSupport);
    }
    None
}

fn obs_issue(l: f64, u: f64, lo: f64, hi: f64) -> Option<IssueCode> {
    if l.is_nan() || u.is_nan() {
        Some(IssueCode::NanValue)
    } else if l > u {
        Some(IssueCode::LoAboveHi)
    } else if u < lo || l > hi || l == f64::INFINITY || u == f64::NEG_INFINITY {
        // `[+∞, +∞]` and `[−∞, −∞]` sit at no point of any support.
        Some(IssueCode::ObsOutsideSupport)
    } else {
        None
    }
}

/// Per-row issues of observation intervals alone (no distribution): at most one per row, in
/// row order. `Err` only when `lo` and `hi` differ in length.
pub fn obs_issues(obs: &Intervals, support: Support) -> KResult<Vec<RowIssue>> {
    check_len("obs.hi", obs.lo.len(), obs.hi.len())?;
    let mut issues = Vec::new();
    for (i, (&l, &u)) in obs.lo.iter().zip(obs.hi).enumerate() {
        if let Some(code) = obs_issue(l, u, support.lo, support.hi) {
            issues.push(RowIssue {
                row: row_u32(i)?,
                code,
            });
        }
    }
    Ok(issues)
}

/// Per-row issues, at most one for the distribution then one for the observation, in row
/// order. A bad row is reported, never an error; `Err` is for batch-level shape problems.
pub fn validate(d: &Dists, obs: Option<&Intervals>) -> KResult<Vec<RowIssue>> {
    let n = d.n()?;
    if let Some(o) = obs {
        for (what, len) in [("obs.lo", o.lo.len()), ("obs.hi", o.hi.len())] {
            check_len(what, n, len)?;
        }
    }
    let k = d.levels.len();
    let (lo, hi) = (d.support.lo, d.support.hi);
    let mut issues = Vec::new();
    for i in 0..n {
        let row = row_u32(i)?;
        let dist = dist_issue(&d.values[i * k..(i + 1) * k], lo, hi);
        let ob = obs.and_then(|o| obs_issue(o.lo[i], o.hi[i], lo, hi));
        issues.extend(
            dist.into_iter()
                .chain(ob)
                .map(|code| RowIssue { row, code }),
        );
    }
    Ok(issues)
}
