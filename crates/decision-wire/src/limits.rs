//! Small numeric rules the spec's validation and the engine's search and summaries share:
//! a parameter's level count and cap, and a quantile's summary key.

/// The most levels one parameter may have; validation refuses a `step` that makes more.
pub const MAX_LEVELS: usize = 10_000;
/// Two levels this close (× the parameter's scale) are one level.
pub const REL_EPS: f64 = 1e-9;

/// How many levels a stepped range makes for these bounds (before its cap); infinite when
/// the span overflows.
pub fn stepped_count(min: f64, max: f64, step: f64) -> f64 {
    let k = ((max - min) / step + REL_EPS).floor().max(0.0);
    let eps = REL_EPS * min.abs().max(max.abs());
    let lands = (max - (min + k * step)).abs() <= eps;
    k + if lands { 1.0 } else { 2.0 }
}

/// A summary's key for quantile `q`: `p` + `round(q × 100)`.
pub fn quantile_key(q: f64) -> String {
    format!("p{}", (q * 100.0).round() as i64)
}
