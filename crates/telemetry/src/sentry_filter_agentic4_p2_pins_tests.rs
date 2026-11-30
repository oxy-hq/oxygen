//! Sentry classification pins for depth agentic-4 P2, 2026-11-30: the Airhouse
//! query connector (`AirhouseConnector`) went from `airhouse::connector` into
//! `agentic-connector`, as `agentic_connector::airhouse`, and the schema
//! naming rule it hides siblings with went from `airhouse::app_schema` into
//! the kernel, as `oxy_shared::app_schema`. Beside `sentry_filter.rs` rather
//! than inside it: that file is at its size budget, and these tests read only
//! its public API.
//!
//! The connector is the data plane: its connection-driver `warn!` and every
//! line a caller logs under it can carry the warehouse's own error text, so
//! Sentry Logs must get shape only. Both paths are in
//! `DATA_PLANE_MODULE_PREFIXES` (the new one is under `agentic_connector`
//! too, and is named on its own so narrowing that prefix cannot drop it), and
//! these pins hold every module of it there at both paths. `app_schema` logs
//! nothing and runs no query: kept, and not the data plane, at both paths.

use tracing::Level;

use crate::sentry_filter::{drop_log, is_data_plane_module, sentry_disposition};

/// The connector's modules, old path and new.
const CONNECTOR_MOVED: &[(&str, &str)] = &[
    ("airhouse::connector", "agentic_connector::airhouse"),
    (
        "airhouse::connector::fetch",
        "agentic_connector::airhouse::fetch",
    ),
    (
        "airhouse::connector::session_state",
        "agentic_connector::airhouse::session_state",
    ),
    (
        "airhouse::connector::statement_kind",
        "agentic_connector::airhouse::statement_kind",
    ),
    (
        "airhouse::connector::typed",
        "agentic_connector::airhouse::typed",
    ),
];

const LEVELS: [Level; 5] = [
    Level::ERROR,
    Level::WARN,
    Level::INFO,
    Level::DEBUG,
    Level::TRACE,
];

/// Both paths are the data plane, so `before_send_log` withholds the body of
/// every line from either, whoever the caller was.
#[test]
fn the_airhouse_connector_is_the_data_plane_at_both_paths() {
    for &(old, new) in CONNECTOR_MOVED {
        assert!(is_data_plane_module(old), "{old}");
        assert!(is_data_plane_module(new), "{new}");
    }
    // Its query spans' explicit target, unchanged by the move.
    assert!(is_data_plane_module("agentic_connector::query"));
}

/// The new path classifies exactly as the old one did, at every level.
#[test]
fn the_airhouse_connector_classifies_alike_after_moving() {
    for &(old, new) in CONNECTOR_MOVED {
        for level in &LEVELS {
            assert_eq!(
                sentry_disposition(old, level),
                sentry_disposition(new, level),
                "{old} -> {new} at {level}"
            );
        }
        assert_eq!(drop_log(Some(old)), drop_log(Some(new)), "{old} -> {new}");
        assert!(!drop_log(Some(new)), "{new}");
    }
}

/// The schema naming rule: kept, not the data plane, alike at both paths.
#[test]
fn app_schema_keeps_its_class_after_moving() {
    let (old, new) = ("airhouse::app_schema", "oxy_shared::app_schema");
    for level in &LEVELS {
        assert_eq!(
            sentry_disposition(old, level),
            sentry_disposition(new, level),
            "{old} -> {new} at {level}"
        );
    }
    for module in [old, new] {
        assert!(!drop_log(Some(module)), "{module}");
        assert!(!is_data_plane_module(module), "{module}");
    }
}
