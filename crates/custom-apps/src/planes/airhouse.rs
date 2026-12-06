//! The Airhouse plane's snapshot window, read from the process environment
//! (`internal-docs/2026-11-02-custom-app-branches-design.md` §5.4). The checks
//! that use it are the kernel's (`oxy_shared::custom_apps_planes::airhouse`,
//! `PlaneSpec::validate`), which take the window as an argument; this module is
//! where it is read, so the warning for a bad value keeps this crate's module
//! path.

use chrono::Duration;

/// Hours a `snapshot` pin stays readable. Airhouse expires DuckLake
/// snapshots older than its retention — one day on our deployments (the
/// compaction drain's `expireRetentionDays: 1`), not the chart's thirty — so
/// a pin older than this reads a snapshot that may be gone.
pub const SNAPSHOT_WINDOW_VAR: &str = "OXY_AIRHOUSE_SNAPSHOT_WINDOW_HOURS";
pub const DEFAULT_SNAPSHOT_WINDOW_HOURS: i64 = 24;

/// How long a `snapshot` pin stays readable: [`SNAPSHOT_WINDOW_VAR`] hours,
/// or [`DEFAULT_SNAPSHOT_WINDOW_HOURS`]. A value that is not a positive
/// whole number of hours is ignored, with a warning.
pub fn snapshot_window() -> Duration {
    Duration::hours(parse_window_hours(
        std::env::var(SNAPSHOT_WINDOW_VAR).ok().as_deref(),
    ))
}

pub(super) fn parse_window_hours(value: Option<&str>) -> i64 {
    parse_window_hours_warning(value, &WARN_ONCE)
}

/// The one process-wide warning latch: `snapshot_window` runs on every
/// `PlaneSpec::validate`, so a bad value is reported once, not per call.
static WARN_ONCE: std::sync::Once = std::sync::Once::new();

/// [`parse_window_hours`] with the warning latch passed in, so a test can use its own.
pub(super) fn parse_window_hours_warning(value: Option<&str>, warned: &std::sync::Once) -> i64 {
    match value.map(str::trim) {
        None | Some("") => DEFAULT_SNAPSHOT_WINDOW_HOURS,
        Some(v) => match v.parse::<i64>() {
            Ok(hours) if hours > 0 => hours,
            _ => {
                warned.call_once(|| {
                    tracing::warn!(
                        value = v,
                        "{SNAPSHOT_WINDOW_VAR} is not a positive number of hours; using the default"
                    );
                });
                DEFAULT_SNAPSHOT_WINDOW_HOURS
            }
        },
    }
}

#[cfg(test)]
#[path = "airhouse_tests.rs"]
mod tests;
