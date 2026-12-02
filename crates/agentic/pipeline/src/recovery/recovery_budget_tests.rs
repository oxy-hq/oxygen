//! The recovery budget (moved out of `recovery.rs` to keep it under its recorded size).

use super::*;

#[test]
fn a_run_is_driven_exactly_max_recovery_attempts_times() {
    // `increment_attempt` returns the NEW value and the column starts at 0,
    // so the Nth recovery observes N. Four drives, then retirement.
    for attempt in 1..=MAX_RECOVERY_ATTEMPTS {
        assert!(
            !recovery_budget_exhausted(attempt),
            "attempt {attempt} must still be allowed to drive"
        );
    }
    assert!(
        recovery_budget_exhausted(MAX_RECOVERY_ATTEMPTS + 1),
        "the drive after the budget must retire the run"
    );
}

#[test]
fn budget_is_four_and_bounded_at_both_ends() {
    // Pinned deliberately: this number is the whole guard. Raising it is a
    // decision, not a refactor.
    assert_eq!(MAX_RECOVERY_ATTEMPTS, 4);
    // A fresh run (never recovered) is never retired by this check...
    assert!(!recovery_budget_exhausted(0));
    // ...and no value above the budget escapes it.
    assert!(recovery_budget_exhausted(i32::MAX));
}
