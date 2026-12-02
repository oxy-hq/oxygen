//! Review I3: a run that keeps detail holds every frame of every step of every scenario of
//! the rows it keeps until it summarizes them, so its raw size is refused before it runs,
//! over `OXY_DECISION_MAX_DETAIL_VALUES`, with the estimate and the cap.

use super::super::caps::{self, Caps, ServerCaps, Work, effective};
use super::super::payload::{Mode, RequestBudgets};
use super::spec;

#[test]
fn decision_server_caps_read_the_detail_value_cap() {
    assert_eq!(ServerCaps::default().max_detail_values, 5_000_000);
    let set = ServerCaps::from_lookup(|k| {
        (k == "OXY_DECISION_MAX_DETAIL_VALUES").then(|| "42".to_string())
    });
    assert_eq!(set.max_detail_values, 42);
    let caps = effective(set, None, RequestBudgets::default());
    assert_eq!(caps.max_detail_values, 42, "server only: nothing lowers it");
}

fn caps(max_detail_values: u64) -> Caps {
    Caps {
        max_cells: u64::MAX,
        wall_secs: 60,
        heap_mb: 64,
        max_rows_per_batch: 1000,
        max_detail_values,
    }
}

fn work(mode: Mode, entities: usize, keep_detail: bool) -> Work<'static> {
    Work {
        entities,
        mode,
        candidates: 1,
        keep_detail,
        current: None,
    }
}

/// `evaluate` keeps the baseline and its one candidate: 2 kept × 3 scenarios × 10 entities ×
/// 12 steps × 10 values a row-step (2 number states twice, before and after; 1 delay line;
/// 2 inputs; 2 outputs; 1 action per policy).
#[test]
fn decision_detail_over_its_cap_is_refused_with_the_estimate() {
    let spec = spec();
    let evaluate = work(Mode::Evaluate, 10, true);
    assert!(caps::check(&spec, &evaluate, &caps(7200)).is_ok());
    let refusal = caps::check(&spec, &evaluate, &caps(7199)).unwrap_err().0;
    assert_eq!(
        refusal,
        "detail refused: 2 candidates kept × 3 scenarios × 10 entities × 12 steps × 10 values \
         a row-step = 7200 detail values held before they are summarized, over the cap of \
         7199 (OXY_DECISION_MAX_DETAIL_VALUES); run without detail, or on fewer entities or \
         scenarios"
    );
    assert!(
        caps::check(&spec, &work(Mode::Evaluate, 10, false), &caps(0)).is_ok(),
        "a run without detail keeps none"
    );
    // `optimize` keeps the baseline and `top_k` (5) of a 36-candidate grid: 6 kept.
    let refusal = caps::check(&spec, &work(Mode::Optimize, 10, true), &caps(1))
        .unwrap_err()
        .0;
    assert!(
        refusal.contains("6 candidates kept × 3 scenarios × 10 entities × 12 steps"),
        "{refusal}"
    );
}

/// The held size scales with scenarios, not with the 3 quantiles a summary keeps: 1000
/// scenarios of 500 entities is 120 M values held, refused under the default cap, though
/// its summary (252 000 values) is well under it.
#[test]
fn decision_detail_counts_every_scenario_held() {
    let mut spec = spec();
    spec.scenarios = 1000;
    let cap = ServerCaps::default().max_detail_values;
    let refusal = caps::check(&spec, &work(Mode::Evaluate, 500, true), &caps(cap))
        .expect_err("120 M raw detail values is over 5 M")
        .0;
    assert!(refusal.contains("= 120000000 detail values"), "{refusal}");
}

/// A `top_k` no search can fill is bounded by the search (as the engine bounds it), and an
/// estimate past `u64::MAX` saturates and is refused: never an overflow.
#[test]
fn decision_detail_estimate_never_overflows() {
    let mut spec = spec();
    spec.search.top_k = usize::MAX;
    let refusal = caps::check_detail(&spec, &work(Mode::Optimize, 10, true), &caps(1))
        .unwrap_err()
        .0;
    assert!(
        refusal.contains("37 candidates kept"),
        "the search's 36 grid candidates and the baseline: {refusal}"
    );
    let mut evaluate = work(Mode::Evaluate, usize::MAX, true);
    evaluate.candidates = usize::MAX;
    let refusal = caps::check_detail(&spec, &evaluate, &caps(u64::MAX - 1))
        .unwrap_err()
        .0;
    assert!(
        refusal.contains(&format!("= {} detail values", u64::MAX)),
        "{refusal}"
    );
}

/// A backtest keeps its detail for the report whatever the request says, so its refusal
/// cannot tell the caller to run without detail: it says what a backtest can change.
#[test]
fn decision_detail_refusal_of_a_backtest_says_what_a_backtest_can_change() {
    let refusal = caps::check(&spec(), &work(Mode::Backtest, 10, true), &caps(1))
        .unwrap_err()
        .0;
    assert!(
        refusal.contains("narrow the window or entities"),
        "{refusal}"
    );
    assert!(!refusal.contains("run without detail"), "{refusal}");
}
