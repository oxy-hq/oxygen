//! Sentry classification pins for domain S3-7's CA-c (2026-12-04): the
//! custom-app function seams over the workspace runtime (`OxyFunctionContext`
//! and `DataPlaneQueryExecutor`) went from `oxy-api-custom-apps`
//! (`functions::{function_context, function_query}`) up to the composition
//! root, as `oxy_server::surface_contexts::custom_apps`.
//!
//! The new path keeps the `custom_apps` marker on purpose, so it classifies
//! as both old paths did: dropped, at every level, as a target and as a log's
//! module path. It writes no line (`writes_no_log_lines` there keeps it so).

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, sentry_disposition};

const MOVED: &[(&str, &str)] = &[
    (
        "oxy_api_custom_apps::functions::function_context",
        "oxy_server::surface_contexts::custom_apps",
    ),
    (
        "oxy_api_custom_apps::functions::function_query",
        "oxy_server::surface_contexts::custom_apps",
    ),
];

const LEVELS: [Level; 5] = [
    Level::ERROR,
    Level::WARN,
    Level::INFO,
    Level::DEBUG,
    Level::TRACE,
];

/// Both paths drop at every level: the move changes nothing.
#[test]
fn the_function_seams_are_dropped_at_both_paths() {
    for &(old, new) in MOVED {
        for module in [old, new] {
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
}
