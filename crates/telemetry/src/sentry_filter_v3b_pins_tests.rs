//! Sentry classification pins for V3-b (2026-12-03), which folded the
//! `agentic-semantic` crate into `oxy-airlayer-compat` as its `query` module.
//!
//! `agentic_semantic` is a `DATA_PLANE_MODULE_PREFIXES` row: the compile that
//! picks a rollup writes debug lines naming the workspace's rollups and query,
//! so its Sentry Logs are shaped. At the new path no `agentic_semantic` prefix
//! applies, and compat as a whole is deliberately not the data plane (it
//! executes nothing). Without its own row the moved lines would reach Sentry
//! Logs unshaped, and nothing would turn red. These pins make that a failure.
//!
//! The old path stays pinned too, as the file does for every move. To make
//! room in `sentry_filter.rs`'s size budget for the new row, the legacy-term
//! guards' pin (decompose G2b) moved here from it, unchanged.

use tracing::Level;

use crate::sentry_filter::{
    Disposition, LOG_BODY_WITHHELD, LOG_MODULE_ATTRIBUTE, drop_log, is_data_plane_module,
    sentry_disposition,
};

/// Kept (an `error` is an event, the log not dropped) and the data plane, at
/// the old path and the new one alike.
#[test]
fn the_semantic_compile_stays_the_data_plane_after_the_fold() {
    for module in [
        "agentic_semantic::compile",
        "oxy_airlayer_compat::query",
        "oxy_airlayer_compat::query::compile",
        "oxy_airlayer_compat::query::engine_compile",
    ] {
        assert_eq!(
            sentry_disposition(module, &Level::ERROR),
            Disposition::Event,
            "{module}"
        );
        assert!(!drop_log(Some(module)), "{module}");
        assert!(is_data_plane_module(module), "{module}");
    }
}

/// The new row is one module, matched a segment at a time: the rest of compat,
/// the workspace contract R5 moved off the prefix, and a sibling that shares
/// the row's letters are not the data plane because of it.
#[test]
fn the_query_row_claims_only_its_module() {
    for module in [
        "oxy_airlayer_compat",
        "oxy_airlayer_compat::queryx",
        "oxy_airlayer_compat::engine::query",
        "oxy_airlayer_compat::workspace_semantic::refresh_key_cache",
        "oxy_airlayer_compat::metric_tree",
    ] {
        assert!(!is_data_plane_module(module), "{module}");
    }
}

/// Through `before_send_log` itself: a line from the moved compile leaves with
/// its shape only. The body and the call's fields (here, the rollup SQL) go;
/// the module and location stay.
#[test]
fn a_query_compile_log_is_shaped() {
    let mut log = sentry::protocol::Log {
        level: sentry::protocol::LogLevel::Debug,
        body: "rollup hit: select sum(amount) from orders_by_month".to_string(),
        trace_id: None,
        timestamp: std::time::SystemTime::now(),
        severity_number: None,
        attributes: Default::default(),
    };
    for (key, value) in [
        (
            LOG_MODULE_ATTRIBUTE,
            serde_json::json!("oxy_airlayer_compat::query::compile"),
        ),
        (
            "code.file.path",
            serde_json::json!("crates/infrastructure/semantic/src/query/compile.rs"),
        ),
        (
            "preagg_sql",
            serde_json::json!("select sum(amount) from orders_by_month"),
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
        !shaped.attributes.contains_key("preagg_sql"),
        "a field value survived the shape rule: {:?}",
        shaped.attributes
    );
}

/// The staff console's three legacy-term guards (the `is_oxy_app_admin`
/// wrapper, the door and the per-section capability gate) went down on
/// 2026-11-22, out of `oxy_app::server::api::middlewares` into
/// `oxy_server_authz` (the decompose's G2b). Platform code there, kept and
/// not the data plane; pinned so here: a capability guard that cannot read
/// platform standing is real signal. (`platform_cap_guard`'s own refusals log
/// under the explicit `authz` target, which the move does not change.)
#[test]
fn the_legacy_term_guards_keep_their_sentry_lines_after_the_move() {
    for module in [
        "oxy_server_authz::oxy_app_admin_guard",
        "oxy_server_authz::oxy_owner_or_app_admin_guard",
        "oxy_server_authz::platform_cap_guard",
        // The old paths, as they classified on main.
        "oxy_app::server::api::middlewares::oxy_app_admin_guard",
        "oxy_app::server::api::middlewares::oxy_owner_or_app_admin_guard",
        "oxy_app::server::api::middlewares::platform_cap_guard",
    ] {
        assert_eq!(
            sentry_disposition(module, &Level::ERROR),
            Disposition::Event,
            "{module}"
        );
        assert!(!drop_log(Some(module)), "{module}");
        assert!(!is_data_plane_module(module), "{module}");
    }
}
