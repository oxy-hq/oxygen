//! Sentry classification pins for domain CA3, 2026-12-02: the custom-app data
//! plane's query routes, the metric tree's twins, the one-shot agent ask, its
//! run stream, the automation run and the bundle's thread history went out of
//! `oxy-api-custom-apps` (`oxy_api_custom_apps::agent::*`) into the sibling
//! `oxy-api-custom-apps-agent`, and the function seam's query executor into
//! `oxy-api-custom-apps`' `functions` group. Beside `sentry_filter.rs` rather
//! than inside it: that file is over its size budget, and these tests read only
//! its public API.
//!
//! Every new path keeps the `custom_apps` marker (the crate's lib name carries
//! it), so each line is dropped from every Sentry surface exactly as it was at
//! the old path: an `error!` on a warehouse failure sends nothing to Sentry.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, sentry_disposition};

/// The moved modules, old path then new: the ones that log, and the ones whose
/// pins named them before the move.
const MOVED: [(&str, &str); 14] = [
    (
        "oxy_api_custom_apps::agent::data_plane::query",
        "oxy_api_custom_apps_agent::data_plane::query",
    ),
    (
        "oxy_api_custom_apps::agent::data_plane::semantic_query",
        "oxy_api_custom_apps_agent::data_plane::semantic_query",
    ),
    (
        "oxy_api_custom_apps::agent::data_plane::metric_tree",
        "oxy_api_custom_apps_agent::data_plane::metric_tree",
    ),
    (
        "oxy_api_custom_apps::agent::data_plane::metric_tree_projection",
        "oxy_api_custom_apps_agent::data_plane::metric_tree_projection",
    ),
    (
        "oxy_api_custom_apps::agent::agent_ask",
        "oxy_api_custom_apps_agent::agent_ask",
    ),
    (
        "oxy_api_custom_apps::agent::agent_ask::start",
        "oxy_api_custom_apps_agent::agent_ask::start",
    ),
    (
        "oxy_api_custom_apps::agent::agent_ask::executor",
        "oxy_api_custom_apps_agent::agent_ask::executor",
    ),
    (
        "oxy_api_custom_apps::agent::agent_run_stream",
        "oxy_api_custom_apps_agent::agent_run_stream",
    ),
    (
        "oxy_api_custom_apps::agent::automation_run",
        "oxy_api_custom_apps_agent::automation_run",
    ),
    (
        "oxy_api_custom_apps::agent::automation_run::executor",
        "oxy_api_custom_apps_agent::automation_run::executor",
    ),
    (
        "oxy_api_custom_apps::agent::automation_run::preview_mode",
        "oxy_api_custom_apps_agent::automation_run::preview_mode",
    ),
    (
        "oxy_api_custom_apps::agent::custom_apps_threads",
        "oxy_api_custom_apps_agent::custom_apps_threads",
    ),
    (
        "oxy_api_custom_apps::serve::custom_apps_gates",
        "oxy_api_custom_apps_agent::custom_apps_gates",
    ),
    (
        "oxy_api_custom_apps::agent::data_plane::query",
        "oxy_api_custom_apps::functions::function_query",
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
fn the_moved_modules_are_dropped_at_both_paths() {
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

/// The new crate's lib name is what carries the marker, not a module name:
/// its root and a module named for nothing custom-app is dropped too, so a
/// module added to the crate later is covered without a pin of its own.
#[test]
fn the_agent_piece_is_dropped_by_its_crate_name() {
    for module in [
        "oxy_api_custom_apps_agent",
        "oxy_api_custom_apps_agent::data_plane",
        "oxy_api_custom_apps_agent::agent_ask_staging",
    ] {
        assert_eq!(
            sentry_disposition(module, &Level::ERROR),
            Disposition::Drop,
            "{module}"
        );
        assert!(drop_log(Some(module)), "{module}");
    }
}
