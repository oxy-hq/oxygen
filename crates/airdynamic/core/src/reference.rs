//! Degenerate reference forecasts, entity coverage and concentration (design §8.6).
//!
//! Every producer is compared against `ref:zero` and `ref:seasonal_naive`, quantile vectors
//! (every level at the reference value) built here so the same scoring code runs on them. They
//! are scored only on pinball, CRPS and VWE, which read the quantile vector, never on PIT, log
//! score or coverage, which read F (design §8.6). Coverage and concentration are the unit-weighted
//! shares that accompany each metric.

use crate::dist::{Dists, DistsBuf, Support};
use crate::error::{KResult, KernelError, check_len, row_u32};

/// Which degenerate reference to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    /// A quantile vector with every level at 0.
    Zero,
    /// A quantile vector with every level at the caller's value one season back.
    SeasonalNaive,
}

/// Reference quantile rows (every quantile of row `i` equal to the reference value), plus a
/// flag per row that is `false` where there is no usable reference (the row is filled and must
/// not be scored).
///
/// These are scored only on pinball, CRPS and VWE (§8.6), never on PIT, log score or coverage.
/// Under §8.2's floor rule a value above a finite `support.lo` yields a ramp plus atoms, not a
/// pure point mass; it is exact only on a support bound.
///
/// `Zero` uses `past` only for its length. `SeasonalNaive` flags a `None`, non-finite or
/// out-of-support `past[i]` and fills that row with 0, or with `support.lo` (else `support.hi`)
/// when 0 is outside the support. `levels` must be non-empty, strictly increasing, inside (0, 1).
pub fn reference_dists(
    kind: RefKind,
    past: &[Option<f64>],
    levels: &[f64],
    support: Support,
) -> KResult<(DistsBuf, Vec<bool>)> {
    Dists {
        levels,
        values: &[],
        support,
    }
    .n()?;
    let in_support = |v: f64| v >= support.lo && v <= support.hi;
    let fill = if in_support(0.0) {
        0.0
    } else if support.lo.is_finite() {
        support.lo
    } else {
        support.hi
    };
    let k = levels.len();
    let mut values = Vec::with_capacity(past.len() * k);
    let mut ok = Vec::with_capacity(past.len());
    match kind {
        RefKind::Zero => {
            if !in_support(0.0) {
                return Err(KernelError::Param(
                    "zero reference lies outside the support",
                ));
            }
            values.resize(past.len() * k, 0.0);
            ok.resize(past.len(), true);
        }
        RefKind::SeasonalNaive => {
            for p in past {
                let usable = p.filter(|v| v.is_finite() && in_support(*v));
                ok.push(usable.is_some());
                values.extend(std::iter::repeat_n(usable.unwrap_or(fill), k));
            }
        }
    }
    let buf = DistsBuf {
        levels: levels.to_vec(),
        values,
        support,
    };
    Ok((buf, ok))
}

/// Shares of target entities, and of their units, that have the source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverageShares {
    pub entity_share: f64,
    pub unit_share: f64,
}

/// Which target entities have the source (`present`), by count and by `units`. Empty input and
/// all-zero units give `unit_share = 1`; empty input gives `entity_share = 1`.
pub fn entity_coverage(units: &[f64], present: &[bool]) -> KResult<CoverageShares> {
    let total = checked_total(units, present.len(), "present")?;
    let entity_share = if present.is_empty() {
        1.0
    } else {
        present.iter().filter(|&&p| p).count() as f64 / present.len() as f64
    };
    let unit_share = if total > 0.0 {
        (weighted(units, present) / total).clamp(0.0, 1.0)
    } else {
        1.0
    };
    Ok(CoverageShares {
        entity_share,
        unit_share,
    })
}

/// The top entity's unit share and the new-entity share.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Concentration {
    pub top_idx: Option<u32>,
    pub top_share: f64,
    pub new_share: f64,
}

/// The largest entity by `units` (ties to the lowest index) and the share of units that are
/// new. No units at all (empty or all zero) gives `top_idx = None` and both shares 0.
pub fn concentration(units: &[f64], is_new: &[bool]) -> KResult<Concentration> {
    let total = checked_total(units, is_new.len(), "is_new")?;
    if total <= 0.0 {
        return Ok(Concentration {
            top_idx: None,
            top_share: 0.0,
            new_share: 0.0,
        });
    }
    let (top, max) = units
        .iter()
        .enumerate()
        .fold((0, f64::NEG_INFINITY), |(bi, bv), (i, &v)| {
            if v > bv { (i, v) } else { (bi, bv) }
        });
    Ok(Concentration {
        top_idx: Some(row_u32(top)?),
        top_share: max / total,
        new_share: weighted(units, is_new) / total,
    })
}

/// Sum of `units` after checking the flag length and that each unit is finite and `>= 0`.
fn checked_total(units: &[f64], flags: usize, what: &'static str) -> KResult<f64> {
    check_len(what, units.len(), flags)?;
    if let Some(row) = units.iter().position(|u| !u.is_finite() || *u < 0.0) {
        return Err(KernelError::InvalidRow {
            row,
            reason: "units must be finite and non-negative",
        });
    }
    let total: f64 = units.iter().sum();
    if !total.is_finite() {
        return Err(KernelError::Param("units overflow"));
    }
    Ok(total)
}

fn weighted(units: &[f64], flags: &[bool]) -> f64 {
    units
        .iter()
        .zip(flags)
        .filter(|(_, f)| **f)
        .map(|(u, _)| u)
        .sum()
}
