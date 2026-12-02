//! Review I6: the platform inputs' work is counted against `max_cells` before anything is
//! read, the frozen view at the file's `scenarios`, a backtest's too.

use super::super::budget;
use super::{PROJ, spec};

const LEARNED: &str =
    "{ source: forecast, measure: po.qty, time_dimension: po.day, error_measure: po.past }";
const DECLARED: &str =
    "{ source: forecast, measure: po.qty, time_dimension: po.day, spread: { relative: 0.1 } }";
const CENSORED: &str = "{ source: empirical, measure: sales.price, time_dimension: sales.day, fit_only_when: in_stock }";

/// 3 entities; horizon 14 days, 4 scenarios. `sales.day` reads 70 buckets (8 weeks + the
/// horizon) for `demand` and twice for `price` (its `fit_only_when`); `po.day` reads 70 for
/// `receipts`' measure and 70 for its past forecasts, then its 14-day future. The view
/// samples `demand` and `receipts`.
#[test]
fn input_work_counts_the_view_and_every_read() {
    let s = spec(&[("demand", PROJ), ("receipts", LEARNED), ("price", CENSORED)]);
    assert_eq!(budget::check(&s, 3, None, 1428), Ok(()));
    let refused = budget::check(&s, 3, None, 1427).unwrap_err().0;
    assert_eq!(
        refused,
        "run refused before reading its inputs: 3 entities × 4 scenarios × 14 steps × 2 \
         projection or forecast inputs (the forecast view) + 3 entities × 364 buckets read \
         = 1428 cells, over the budget of 1427"
    );
}

/// A backtest replays one scenario, but its view samples the file's 4 over the window (10
/// days), without the declared-spread forecast (B10). It reads `demand`'s 66-day history
/// (8 weeks + the window) and every input's actuals over the window.
#[test]
fn a_backtests_view_is_counted_at_the_files_scenarios() {
    let s = spec(&[("demand", PROJ), ("receipts", DECLARED)]);
    assert_eq!(budget::check(&s, 2, Some(10), 272), Ok(()));
    let refused = budget::check(&s, 2, Some(10), 271).unwrap_err().0;
    assert_eq!(
        refused,
        "run refused before reading its inputs: 2 entities × 4 scenarios × 10 steps × 1 \
         projection or forecast inputs (the forecast view) + 2 entities × 96 buckets read \
         = 272 cells, over the budget of 271"
    );
}

/// Only `custom` inputs: nothing to read, nothing counted.
#[test]
fn custom_inputs_cost_nothing_before_the_module() {
    assert_eq!(budget::check(&spec(&[]), 1_000_000, None, 0), Ok(()));
}

/// Past `u64` is refused, not wrapped.
#[test]
fn input_work_past_u64_is_refused() {
    let s = spec(&[("demand", PROJ)]);
    let refused = budget::check(&s, usize::MAX, None, u64::MAX).unwrap_err().0;
    assert!(
        refused.contains(&format!("over the budget of {}", u64::MAX)),
        "{refused}"
    );
}

/// A fitted edge reads its lookback for `measure`, `driver_measure` and `fit_only_when`.
#[test]
fn a_fitted_edges_reads_are_counted() {
    let mut s = spec(&[]);
    let edge = "{ action: q, affects: lead, at: 1, source: fitted, measure: sales.units, \
                driver_measure: ads.spend, time_dimension: day, lookback: 100, fit_only_when: in_stock }";
    s.causal
        .push(("ads".into(), serde_yaml::from_str(edge).unwrap()));
    // 3 entities × 100 steps × 3 reads.
    assert_eq!(budget::check(&s, 3, None, 900), Ok(()));
    let refused = budget::check(&s, 3, None, 899).unwrap_err().0;
    assert!(
        refused.contains("3 entities × 300 buckets read = 900 cells"),
        "{refused}"
    );
}
