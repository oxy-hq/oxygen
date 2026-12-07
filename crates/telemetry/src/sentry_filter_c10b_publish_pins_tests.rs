//! Sentry classification pins for custom-apps split C10b, 2026-12-06: the
//! publish saga went out of `oxy-api-custom-apps`
//! (`oxy_api_custom_apps::publish::*`) into the sibling
//! `oxy-api-custom-apps-publish`. Beside `sentry_filter.rs` rather than inside
//! it: that file is over its size budget, and these tests read only its public
//! API.
//!
//! Every new path keeps the `custom_apps` marker (the crate's lib name carries
//! it), so each line is dropped from every Sentry surface exactly as it was at
//! the old path.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, sentry_disposition};

/// The moved modules that log, old path then new.
const MOVED: [(&str, &str); 13] = [
    (
        "oxy_api_custom_apps::publish::custom_apps_agent_publish",
        "oxy_api_custom_apps_publish::custom_apps_agent_publish",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_console_moves",
        "oxy_api_custom_apps_publish::custom_apps_console_moves",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_promote::error",
        "oxy_api_custom_apps_publish::custom_apps_promote::error",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_promote::production",
        "oxy_api_custom_apps_publish::custom_apps_promote::production",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_promote::production_diff",
        "oxy_api_custom_apps_publish::custom_apps_promote::production_diff",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_promote::required_secrets",
        "oxy_api_custom_apps_publish::custom_apps_promote::required_secrets",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_promote::staging",
        "oxy_api_custom_apps_publish::custom_apps_promote::staging",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_publish",
        "oxy_api_custom_apps_publish::custom_apps_publish",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_publish_audit",
        "oxy_api_custom_apps_publish::custom_apps_publish_audit",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_publish_oidc",
        "oxy_api_custom_apps_publish::custom_apps_publish_oidc",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_publish::gc",
        "oxy_api_custom_apps_publish::custom_apps_publish::gc",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_publish::orphan",
        "oxy_api_custom_apps_publish::custom_apps_publish::orphan",
    ),
    (
        "oxy_api_custom_apps::publish::custom_apps_publish::pipeline",
        "oxy_api_custom_apps_publish::custom_apps_publish::pipeline",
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
fn the_moved_publish_modules_are_dropped_at_both_paths() {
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
/// added to it later are dropped without a pin of their own.
#[test]
fn the_publish_piece_is_dropped_by_its_crate_name() {
    for module in [
        "oxy_api_custom_apps_publish",
        "oxy_api_custom_apps_publish::app_lifecycle",
        "oxy_api_custom_apps_publish::custom_apps_seed_moves",
    ] {
        assert_eq!(
            sentry_disposition(module, &Level::ERROR),
            Disposition::Drop,
            "{module}"
        );
        assert!(drop_log(Some(module)), "{module}");
    }
}
