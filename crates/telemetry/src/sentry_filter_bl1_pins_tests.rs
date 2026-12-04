//! Sentry classification pins for the background drivers, which went up from
//! `oxy-app` (`server::router::{recovery, periodic, drive_policy,
//! run_retention, fleet_jobs}` and `server::{audit_anchor, token_usage_flush}`)
//! into `oxy-server`'s `drivers` in decompose BL1 (2026-11-23). Beside
//! `sentry_filter.rs` rather than inside it: that file is over its size budget,
//! and these tests read only its public API.
//!
//! The new paths read `oxy::drivers::…` in the binary and `oxy_server::drivers::…`
//! since decompose LT gave the crate a library (`sentry_filter_lt_pins_tests`
//! pins the two alike). None may read as the data plane (`oxy::connector`) or
//! as custom-app code (`oxy::app_function`); the match is segment-aware, and
//! `drivers` is neither.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// The module path of every module BL1 moved. Most of the drivers' lines name
/// `target: "recovery"` or `"background"`, which the move does not touch; the
/// rest log under the module path pinned here.
fn moved_modules() -> Vec<String> {
    let mut modules = Vec::new();
    for module in [
        "recovery",
        "periodic",
        "periodic::claim",
        "periodic::metrics",
        "periodic::monitors",
        "periodic::reconcile",
        "drive_policy",
        "run_retention",
        "fleet_jobs",
        "audit_anchor",
        "token_usage_flush",
    ] {
        modules.push(format!("oxy_server::drivers::{module}"));
    }
    modules
}

/// Platform code: kept (an `error` is an event, nothing is dropped) and not
/// the data plane.
#[test]
fn the_bl1_drivers_keep_their_sentry_lines_after_moving_up() {
    for module in &moved_modules() {
        assert_eq!(
            sentry_disposition(module, &Level::ERROR),
            Disposition::Event,
            "{module}"
        );
        assert!(!drop_log(Some(module)), "{module}");
        assert!(!is_data_plane_module(module), "{module}");
    }
}

/// Every level below ERROR is a breadcrumb, until DEBUG and TRACE, which reach
/// no surface.
#[test]
fn the_bl1_drivers_classify_by_level() {
    for module in &moved_modules() {
        for (level, expected) in [
            (Level::WARN, Disposition::Breadcrumb),
            (Level::INFO, Disposition::Breadcrumb),
            (Level::DEBUG, Disposition::Drop),
            (Level::TRACE, Disposition::Drop),
        ] {
            assert_eq!(
                sentry_disposition(module, &level),
                expected,
                "{module} at {level}"
            );
        }
    }
}
