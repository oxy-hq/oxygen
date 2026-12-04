//! Sentry classification pins for domain S3-7's CA-d2 (2026-12-04): the
//! custom-app data plane (`oxy-api-custom-apps-agent`'s `data_plane`) reads the
//! workspace runtime through its own port, whose one adapter is
//! `oxy_server::surface_contexts::custom_apps_agent`.
//!
//! - The adapter keeps the `custom_apps` marker on purpose, so whatever it
//!   ever writes is dropped, as the surface's own lines are. It writes no line
//!   today: every line on its path is the workspace runtime's, under the
//!   runtime's module paths, which did not move.
//! - One line did move: the metric-tree twins' "semantic-analysis serialize
//!   failed" error, which `oxy_workspace_runtime::semantic_boundary::cache_store`
//!   wrote (a data-plane path: shaped) and the surface's own
//!   `custom_apps_gates::cache_store` now writes (dropped), as
//!   `oxy-api-world-model`'s customer-app twins already did. Stricter, never
//!   looser: no tenant text reaches Sentry either way.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, sentry_disposition};

const DROPPED: &[&str] = &[
    "oxy_server::surface_contexts::custom_apps_agent",
    "oxy_api_custom_apps_agent::custom_apps_gates",
];

const LEVELS: [Level; 5] = [
    Level::ERROR,
    Level::WARN,
    Level::INFO,
    Level::DEBUG,
    Level::TRACE,
];

/// The adapter and the line's new home drop at every level.
#[test]
fn the_data_plane_port_paths_are_dropped() {
    for module in DROPPED {
        for level in &LEVELS {
            assert_eq!(
                sentry_disposition(module, level),
                Disposition::Drop,
                "{module} at {level}"
            );
        }
        assert!(drop_log(Some(module)), "{module}");
    }
}
