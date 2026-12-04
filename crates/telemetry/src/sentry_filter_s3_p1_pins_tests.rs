//! Sentry classification pins for domain S3-7's P-1 (2026-12-04): the
//! workspace-preview connector (`PreviewAirhouseConnector`, `connector_on`),
//! its batch planner, its ports and the backend's values went from
//! `oxy_workspace_runtime::preview_airhouse` into
//! `agentic_connector::preview_airhouse`. The pool-backed `AirhouseBackend`
//! stayed at the old path.
//!
//! **The classification tightens, on purpose.** At the old paths these were
//! platform code (`sentry_filter_w3_pins_tests` still holds that for them).
//! Under `agentic_connector` they fall inside a `DATA_PLANE_MODULE_PREFIXES`
//! row, so a Sentry Log from any of them leaves with its shape only: the
//! connector sends a preview run's SQL to a tenant Airhouse, so a line from it
//! can carry tenant text. Events are unchanged.

use tracing::Level;

use crate::sentry_filter::{
    Disposition, LOG_BODY_WITHHELD, LOG_MODULE_ATTRIBUTE, drop_log, is_data_plane_module,
    sentry_disposition,
};

/// The moved modules, old path and new.
const MOVED: &[(&str, &str)] = &[
    (
        "oxy_workspace_runtime::preview_airhouse",
        "agentic_connector::preview_airhouse",
    ),
    (
        "oxy_workspace_runtime::preview_airhouse::backend",
        "agentic_connector::preview_airhouse::backend",
    ),
    (
        "oxy_workspace_runtime::preview_airhouse::batch",
        "agentic_connector::preview_airhouse::batch",
    ),
    (
        "oxy_workspace_runtime::preview_airhouse::ports",
        "agentic_connector::preview_airhouse::ports",
    ),
];

const LEVELS: [Level; 5] = [
    Level::ERROR,
    Level::WARN,
    Level::INFO,
    Level::DEBUG,
    Level::TRACE,
];

/// The new paths are the data plane; the old ones (and the backend that
/// stayed there) are not. Neither is dropped outright.
#[test]
fn the_preview_connector_is_the_data_plane_at_its_new_path() {
    for &(old, new) in MOVED {
        assert!(!is_data_plane_module(old), "{old}");
        assert!(is_data_plane_module(new), "{new}");
        assert!(!drop_log(Some(old)), "{old}");
        assert!(!drop_log(Some(new)), "{new}");
    }
}

/// Events are judged by level, not by the data-plane row.
#[test]
fn the_preview_connector_keeps_its_event_classification() {
    for &(old, new) in MOVED {
        for level in &LEVELS {
            assert_eq!(
                sentry_disposition(old, level),
                sentry_disposition(new, level),
                "{old} -> {new} at {level}"
            );
        }
        assert_eq!(
            sentry_disposition(new, &Level::ERROR),
            Disposition::Event,
            "{new}"
        );
    }
}

/// Through `before_send_log` itself: a line from the connector's new path
/// leaves with its shape only.
#[test]
fn a_preview_connector_log_is_shaped() {
    let mut log = sentry::protocol::Log {
        level: sentry::protocol::LogLevel::Warn,
        body: "refused: INSERT INTO sales.orders SELECT * FROM staging".to_string(),
        trace_id: None,
        timestamp: std::time::SystemTime::now(),
        severity_number: None,
        attributes: Default::default(),
    };
    for (key, value) in [
        (
            LOG_MODULE_ATTRIBUTE,
            serde_json::json!("agentic_connector::preview_airhouse"),
        ),
        (
            "code.file.path",
            serde_json::json!("crates/agentic/connector/src/preview_airhouse.rs"),
        ),
        (
            "sql",
            serde_json::json!("INSERT INTO sales.orders SELECT * FROM staging"),
        ),
    ] {
        log.attributes
            .insert(key.to_string(), sentry::protocol::LogAttribute(value));
    }

    let shaped = crate::sentry_config::filter_log(log).expect("shaped, not dropped");

    assert_eq!(shaped.body, LOG_BODY_WITHHELD);
    assert!(shaped.attributes.contains_key(LOG_MODULE_ATTRIBUTE));
    assert!(shaped.attributes.contains_key("code.file.path"));
    assert!(
        !shaped.attributes.contains_key("sql"),
        "a field value survived the shape rule: {:?}",
        shaped.attributes
    );
}
