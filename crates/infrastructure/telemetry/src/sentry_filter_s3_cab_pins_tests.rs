//! Sentry classification pins for domain S3-7's CA-b (2026-12-04): the write
//! hold (`write_hold`, its holding connector and that connector's Postgres
//! session), the statement classifier (`sql_kind`) and the JSON half of the
//! typed row sinks went from `oxy-workspace-runtime` into `agentic-connector`,
//! as `agentic_connector::{write_hold, sql_kind, typed_rows}`.
//!
//! **The classification tightens, on purpose.** At the old paths these
//! modules were platform code: kept, and not the data plane (E10's pins,
//! `sentry_filter_e10_pins_tests`, still hold that for the old paths). Under
//! `agentic_connector` they fall inside a `DATA_PLANE_MODULE_PREFIXES` row,
//! so a Sentry Log from any of them leaves with its shape only. That is the
//! right side to err on: the holding connector forwards a caller's SQL and the
//! row sinks drain a warehouse's rows, so a line from either can carry
//! tenant text. None of them writes a log line today, so nothing visible
//! changes; these pins make sure the day one does, its body does not reach
//! Sentry. Events are unchanged: an `error!` is an event at both paths.

use tracing::Level;

use crate::sentry_filter::{
    Disposition, LOG_BODY_WITHHELD, LOG_MODULE_ATTRIBUTE, drop_log, is_data_plane_module,
    sentry_disposition,
};

/// The moved modules, old path and new.
const MOVED: &[(&str, &str)] = &[
    (
        "oxy_workspace_runtime::write_hold",
        "agentic_connector::write_hold",
    ),
    (
        "oxy_workspace_runtime::write_hold::connector",
        "agentic_connector::write_hold::connector",
    ),
    (
        "oxy_workspace_runtime::write_hold::connector::pg",
        "agentic_connector::write_hold::connector::pg",
    ),
    (
        "oxy_workspace_runtime::sql_kind",
        "agentic_connector::sql_kind",
    ),
    (
        "oxy_workspace_runtime::typed_stream",
        "agentic_connector::typed_rows",
    ),
];

const LEVELS: [Level; 5] = [
    Level::ERROR,
    Level::WARN,
    Level::INFO,
    Level::DEBUG,
    Level::TRACE,
];

/// The new paths are the data plane; the old ones were not. Neither is a
/// custom-app module, so neither path's line is dropped outright.
#[test]
fn the_moved_modules_are_the_data_plane_at_their_new_paths() {
    for &(old, new) in MOVED {
        assert!(!is_data_plane_module(old), "{old}");
        assert!(is_data_plane_module(new), "{new}");
        assert!(!drop_log(Some(old)), "{old}");
        assert!(!drop_log(Some(new)), "{new}");
    }
}

/// Events are judged by level, not by the data-plane row: every level
/// classifies the same at the new path as at the old one, and an `error!`
/// stays an event.
#[test]
fn the_moved_modules_keep_their_event_classification() {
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

/// The classifier moved on into the kernel (custom-apps split B2 prep,
/// 2026-12-05), as `oxy_sql_rules::sql_kind`, and keeps exactly the
/// classification it had under `agentic_connector`: the data plane, not
/// dropped, and the same disposition at every level. Its own row in
/// `DATA_PLANE_MODULE_PREFIXES` holds that, since the rest of
/// `oxy_sql_rules` is not the data plane.
#[test]
fn the_classifier_keeps_its_classification_in_the_kernel() {
    let (old, new) = ("agentic_connector::sql_kind", "oxy_sql_rules::sql_kind");
    assert!(is_data_plane_module(new), "{new}");
    assert!(!drop_log(Some(new)), "{new}");
    assert_eq!(is_data_plane_module(old), is_data_plane_module(new));
    for level in &LEVELS {
        assert_eq!(
            sentry_disposition(old, level),
            sentry_disposition(new, level),
            "{old} -> {new} at {level}"
        );
    }
    assert!(!is_data_plane_module("oxy_sql_rules::sql_rules"));
}

/// Through `before_send_log` itself: a line from the holding connector's new
/// path leaves with its shape only. The body and the call's fields (here, the
/// held statement) go; the module and location stay.
#[test]
fn a_write_hold_log_is_shaped() {
    let mut log = sentry::protocol::Log {
        level: sentry::protocol::LogLevel::Warn,
        body: "held: DELETE FROM customers WHERE email = 'a@b.c'".to_string(),
        trace_id: None,
        timestamp: std::time::SystemTime::now(),
        severity_number: None,
        attributes: Default::default(),
    };
    for (key, value) in [
        (
            LOG_MODULE_ATTRIBUTE,
            serde_json::json!("agentic_connector::write_hold::connector"),
        ),
        (
            "code.file.path",
            serde_json::json!("crates/agentic/connector/src/write_hold/connector.rs"),
        ),
        (
            "statement",
            serde_json::json!("DELETE FROM customers WHERE email = 'a@b.c'"),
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
        !shaped.attributes.contains_key("statement"),
        "a field value survived the shape rule: {:?}",
        shaped.attributes
    );
}
