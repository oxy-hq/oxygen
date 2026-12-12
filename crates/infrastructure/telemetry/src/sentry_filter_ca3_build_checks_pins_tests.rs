//! Sentry classification pins for domain CA3's second cut, 2026-12-02: the
//! promote checks went out of `oxy-api-custom-apps`
//! (`oxy_api_custom_apps::build_checks::custom_apps_build_checks::*`) into the
//! sibling `oxy-api-custom-apps-build-checks`, and their producer (the moves'
//! queue and the task) into `oxy-custom-apps`' `build_checks`. Beside
//! `sentry_filter.rs` rather than inside it: that file is over its size
//! budget, and these tests read only its public API.
//!
//! Every new path keeps the `custom_apps` marker (the crate's lib name carries
//! it), so each line is dropped from every Sentry surface exactly as it was at
//! the old path.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, sentry_disposition};

/// The moved modules that log, old path then new.
const MOVED: [(&str, &str); 18] = [
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::ai::executor",
        "oxy_api_custom_apps_build_checks::ai::executor",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::ai::inputs",
        "oxy_api_custom_apps_build_checks::ai::inputs",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::ai::run",
        "oxy_api_custom_apps_build_checks::ai::run",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::ai::task",
        "oxy_api_custom_apps_build_checks::ai::task",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::dispatch",
        "oxy_api_custom_apps_build_checks::dispatch",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::error",
        "oxy_api_custom_apps_build_checks::error",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::executor",
        "oxy_api_custom_apps_build_checks::executor",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::files",
        "oxy_api_custom_apps_build_checks::files",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::functions",
        "oxy_api_custom_apps_build_checks::functions",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::production::failed",
        "oxy_api_custom_apps_build_checks::production::failed",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::production::followup",
        "oxy_api_custom_apps_build_checks::production::followup",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::production::rollback",
        "oxy_api_custom_apps_build_checks::production::rollback",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::runner::claim",
        "oxy_api_custom_apps_build_checks::runner::claim",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::runner::handlers",
        "oxy_api_custom_apps_build_checks::runner::handlers",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::runner::report",
        "oxy_api_custom_apps_build_checks::runner::report",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::settled",
        "oxy_api_custom_apps_build_checks::settled",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::queue",
        "oxy_custom_apps::core::build_checks::queue",
    ),
    (
        "oxy_api_custom_apps::build_checks::custom_apps_build_checks::task",
        "oxy_custom_apps::core::build_checks::task",
    ),
];

const ALL_LEVELS: [Level; 5] = [
    Level::ERROR,
    Level::WARN,
    Level::INFO,
    Level::DEBUG,
    Level::TRACE,
];

/// Both paths drop at every level, as a target (barrier 1) and as a log's
/// module path (barrier 2): the move changes nothing in either direction.
#[test]
fn the_moved_build_check_modules_are_dropped_at_both_paths() {
    for (old, new) in MOVED {
        for module in [old, new] {
            for level in ALL_LEVELS {
                assert_eq!(
                    sentry_disposition(module, &level),
                    Disposition::Drop,
                    "{module} at {level}"
                );
            }
            assert!(drop_log(Some(module)), "{module}");
        }
    }
}

/// The new crate's lib name is what carries the marker: its root and a module
/// named for nothing custom-app are dropped too, so a module added to the
/// crate later is covered without a pin of its own.
#[test]
fn the_build_checks_piece_is_dropped_by_its_crate_name() {
    for module in [
        "oxy_api_custom_apps_build_checks",
        "oxy_api_custom_apps_build_checks::runner",
        "oxy_api_custom_apps_build_checks::production",
    ] {
        assert_eq!(
            sentry_disposition(module, &Level::ERROR),
            Disposition::Drop,
            "{module}"
        );
        assert!(drop_log(Some(module)), "{module}");
    }
}
