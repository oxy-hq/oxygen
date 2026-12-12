use crate::custom_app_environment::AppEnvironment;
use chrono::{Duration, TimeZone, Utc};

use super::*;

/// The window `snapshot_window` reads when its variable is unset.
fn day() -> Duration {
    Duration::hours(24)
}

fn sandbox() -> AppEnvironment {
    AppEnvironment::parse("dev-a1").expect("a sandbox")
}

#[test]
fn a_pin_reads_within_the_window_only() {
    let now = Utc.with_ymd_and_hms(2026, 11, 2, 12, 0, 0).unwrap();
    let window = Duration::hours(24);
    assert_eq!(pin_refusal(now - Duration::hours(23), now, window), None);
    assert_eq!(pin_refusal(now, now, window), None);
    let stale = pin_refusal(now - Duration::hours(25), now, window).expect("stale");
    assert!(stale.contains("older than 24 hours"), "{stale}");
    let future = pin_refusal(now + Duration::minutes(1), now, window).expect("future");
    assert!(future.contains("in the future"), "{future}");
}

/// Staging is never torn down, so it may not hold copies of production:
/// both overlay modes are refused there, with the reason.
#[test]
fn staging_refuses_the_overlay_modes() {
    let now = Utc::now();
    for mode in [AirhouseMode::Branch, AirhouseMode::Snapshot] {
        let why = check(mode, &AppEnvironment::Staging, None, now, day()).expect_err("staging");
        assert!(why.contains("sandboxes only"), "{why}");
        assert!(why.contains("30 days"), "{why}");
        assert!(why.contains("write-only"), "{why}");
        check(mode, &sandbox(), None, now, day()).expect("a sandbox may");
    }
    check(
        AirhouseMode::WriteOnly,
        &AppEnvironment::Staging,
        None,
        now,
        day(),
    )
    .expect("the default");
}

#[test]
fn snapshot_refuses_a_fork_point_outside_the_window() {
    let now = Utc::now();
    let old = Some(now - Duration::days(3));
    let why = check(AirhouseMode::Snapshot, &sandbox(), old, now, day()).expect_err("stale");
    assert!(why.contains("--at"), "{why}");
    check(
        AirhouseMode::Snapshot,
        &sandbox(),
        Some(now - Duration::hours(1)),
        now,
        day(),
    )
    .expect("recent");
    check(AirhouseMode::Snapshot, &sandbox(), None, now, day()).expect("pins now");
    // Only `snapshot` reads at the fork point.
    check(AirhouseMode::Branch, &sandbox(), old, now, day()).expect("branch copies live");
}
