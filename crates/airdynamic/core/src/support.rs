//! Out-of-support detection (design §8.4) and support overlap (§10.4).
//!
//! Marginal only: equal-count quantile bins per feature plus a tail range. No joint density.

use crate::error::{KResult, KernelError, check_len};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SupportParams {
    /// Equal-count bins per feature (default 20).
    pub bins: u16,
    /// Tail mass excluded at each end, `[0, 0.5)` (default 0.005).
    pub tail: f64,
    /// A bin with fewer rows is sparse (default 20).
    pub n_min: u64,
}

/// Bins are flat: `feature[i]` owns bin `i`, in ascending value order per feature.
#[derive(Debug, Clone, PartialEq)]
pub struct SupportSummary {
    pub feature: Vec<u16>,
    pub bin_lo: Vec<f64>,
    pub bin_hi: Vec<f64>,
    pub count: Vec<u64>,
    /// Per feature: the `tail` and `1 − tail` sample quantiles.
    pub range_lo: Vec<f64>,
    pub range_hi: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverlapOut {
    /// Per feature: share of target rows outside that feature's range or in a sparse bin.
    pub out_share: Vec<f64>,
    /// Share of target rows with any violation.
    pub any_out: f64,
    pub dist_p50: f64,
    pub dist_p95: f64,
}

fn check_params(p: &SupportParams) -> KResult<()> {
    if p.bins == 0 {
        return Err(KernelError::Param("bins must be >= 1"));
    }
    if !(p.tail >= 0.0 && p.tail < 0.5) {
        return Err(KernelError::Param("tail must be in [0, 0.5)"));
    }
    Ok(())
}

/// The most features a summary can index: `support_check` reports feature `f` as `f + 1` in
/// a `u16`.
const MAX_FEATURES: usize = u16::MAX as usize - 1;

fn check_feature_count(nf: usize) -> KResult<()> {
    if nf > MAX_FEATURES {
        return Err(KernelError::Param("at most 65,534 features"));
    }
    Ok(())
}

/// Common length of the columns; NaN is refused, as are more than `u16::MAX − 1` columns.
fn columns(features: &[&[f64]]) -> KResult<usize> {
    check_feature_count(features.len())?;
    let n = features.first().map_or(0, |c| c.len());
    for c in features {
        check_len("feature column", n, c.len())?;
        if let Some(row) = c.iter().position(|x| !x.is_finite()) {
            return Err(KernelError::InvalidRow {
                row,
                reason: "non-finite feature",
            });
        }
    }
    Ok(n)
}

/// Type-7 sample quantile of an ascending, non-empty slice.
fn quantile7(sorted: &[f64], p: f64) -> f64 {
    let h = (sorted.len() - 1) as f64 * p;
    let lo = h.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    sorted[lo] + (h - lo as f64) * (sorted[hi] - sorted[lo])
}

/// Fits equal-count bins. Fitting needs data, so an empty history is `Param`: a documented
/// exemption from the empty-batch rule (`support_check` and `support_overlap` accept an
/// empty target).
///
/// The bin count adapts to the history: `b = clamp(floor(n / n_min), 1, bins)` (`bins` when
/// `n_min` is 0), so every bin holds at least `n_min` rows and a short history is not flagged
/// wholesale for bins it was too short to fill. With `n < n_min` there is one bin holding
/// fewer than `n_min` rows, so every target row is flagged: an honest "thin history".
pub fn support_fit(features: &[&[f64]], p: &SupportParams) -> KResult<SupportSummary> {
    check_params(p)?;
    let n = columns(features)?;
    if n == 0 {
        return Err(KernelError::Param("empty history"));
    }
    let mut s = SupportSummary {
        feature: vec![],
        bin_lo: vec![],
        bin_hi: vec![],
        count: vec![],
        range_lo: vec![],
        range_hi: vec![],
    };
    let b = bin_count_for(n, p);
    for (f, col) in features.iter().enumerate() {
        let mut v = col.to_vec();
        v.sort_by(f64::total_cmp);
        s.range_lo.push(quantile7(&v, p.tail));
        s.range_hi.push(quantile7(&v, 1.0 - p.tail));
        for k in 0..b {
            let chunk = &v[k * n / b..(k + 1) * n / b];
            if let (Some(&lo), Some(&hi)) = (chunk.first(), chunk.last()) {
                s.feature.push(f as u16);
                s.bin_lo.push(lo);
                s.bin_hi.push(hi);
                s.count.push(chunk.len() as u64);
            }
        }
    }
    Ok(s)
}

/// `clamp(floor(n / n_min), 1, bins)`; `bins` when `n_min` is 0.
fn bin_count_for(n: usize, p: &SupportParams) -> usize {
    let bins = usize::from(p.bins);
    let per_min = usize::try_from(p.n_min).unwrap_or(usize::MAX);
    n.checked_div(per_min).unwrap_or(bins).clamp(1, bins)
}

/// Each feature's bin range in `s.feature`, which is non-decreasing (`check_summary`).
fn bin_ranges(s: &SupportSummary) -> Vec<std::ops::Range<usize>> {
    (0..s.range_lo.len())
        .map(|f| {
            let lo = s.feature.partition_point(|&g| usize::from(g) < f);
            let hi = s.feature.partition_point(|&g| usize::from(g) <= f);
            lo..hi
        })
        .collect()
}

/// Count of the first bin in `range` whose upper edge is at or above `x`.
fn bin_count(s: &SupportSummary, range: &std::ops::Range<usize>, x: f64) -> Option<u64> {
    let i = range.start + s.bin_hi[range.clone()].partition_point(|&h| h < x);
    (i < range.end).then(|| s.count[i])
}

fn violates(
    s: &SupportSummary,
    ranges: &[std::ops::Range<usize>],
    f: usize,
    x: f64,
    n_min: u64,
) -> bool {
    x < s.range_lo[f] || x > s.range_hi[f] || bin_count(s, &ranges[f], x).is_none_or(|c| c < n_min)
}

/// A summary's columns agree: the four bin columns share a length, so do the two range
/// columns, and every bin names a feature the ranges cover. Anything else is `Shape`.
fn check_summary(s: &SupportSummary) -> KResult<()> {
    let nb = s.feature.len();
    for (what, got) in [
        ("bin_lo", s.bin_lo.len()),
        ("bin_hi", s.bin_hi.len()),
        ("count", s.count.len()),
    ] {
        check_len(what, nb, got)?;
    }
    let nf = s.range_lo.len();
    check_len("range_hi", nf, s.range_hi.len())?;
    if let Some(&f) = s.feature.iter().find(|&&f| usize::from(f) >= nf) {
        return Err(KernelError::shape(
            "feature index (below the range count)",
            nf,
            usize::from(f),
        ));
    }
    match s.feature.windows(2).find(|w| w[0] > w[1]) {
        Some(w) => Err(KernelError::shape(
            "feature column (non-decreasing)",
            usize::from(w[0]),
            usize::from(w[1]),
        )),
        None => Ok(()),
    }
}

fn target_rows(s: &SupportSummary, target: &[&[f64]]) -> KResult<usize> {
    check_feature_count(target.len())?;
    check_summary(s)?;
    check_len("feature count", s.range_lo.len(), target.len())?;
    columns(target)
}

/// `0` in support, else the first violating feature's index + 1.
pub fn support_check(
    s: &SupportSummary,
    features: &[&[f64]],
    p: &SupportParams,
) -> KResult<Vec<u16>> {
    let n = target_rows(s, features)?;
    let ranges = bin_ranges(s);
    Ok((0..n)
        .map(|i| {
            (0..features.len())
                .find(|&f| violates(s, &ranges, f, features[f][i], p.n_min))
                .map_or(0, |f| f as u16 + 1)
        })
        .collect())
}

/// Distance outside the source range, in units of the range (unit width when it is empty).
fn distance(s: &SupportSummary, f: usize, x: f64) -> f64 {
    let width = s.range_hi[f] - s.range_lo[f];
    let out = (s.range_lo[f] - x).max(x - s.range_hi[f]).max(0.0);
    let w = if width > 0.0 { width } else { 1.0 };
    out / w
}

pub fn support_overlap(
    src: &SupportSummary,
    target: &[&[f64]],
    p: &SupportParams,
) -> KResult<OverlapOut> {
    let n = target_rows(src, target)?;
    let nf = target.len();
    let ranges = bin_ranges(src);
    if n == 0 {
        return Ok(OverlapOut {
            out_share: vec![0.0; nf],
            any_out: 0.0,
            dist_p50: 0.0,
            dist_p95: 0.0,
        });
    }
    let mut out_n = vec![0usize; nf];
    let mut any = 0usize;
    let mut dist = Vec::with_capacity(n);
    for i in 0..n {
        let mut hit = false;
        let mut d = 0.0f64;
        for (f, col) in target.iter().enumerate() {
            if violates(src, &ranges, f, col[i], p.n_min) {
                out_n[f] += 1;
                hit = true;
            }
            d = d.max(distance(src, f, col[i]));
        }
        any += usize::from(hit);
        dist.push(d);
    }
    dist.sort_by(f64::total_cmp);
    let nn = n as f64;
    Ok(OverlapOut {
        out_share: out_n.iter().map(|&c| c as f64 / nn).collect(),
        any_out: any as f64 / nn,
        dist_p50: quantile7(&dist, 0.5),
        dist_p95: quantile7(&dist, 0.95),
    })
}
