//! Sentry classification pins for decompose LIFT (2026-11-23), which moved the
//! router assembly up from `oxy-app` into `oxy-server`'s library: the router
//! and its middlewares, the admin console shell, the route-role installer and
//! its tests' files, the local `/setup` handlers and the boot's auth-provider
//! check. Beside `sentry_filter.rs` rather than inside it: that file is over
//! its size budget, and these tests read only its public API.
//!
//! Since decompose LT the library logs as `oxy_server::…`, an ident no rule
//! shares with core's `oxy::…`, so nothing moved here can read as
//! `oxy::connector` or `oxy::app_function`. Every moved module is listed at
//! its live path.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// Every non-test module the lift moved, at its live path.
/// `server::router::workspace_cache`, a re-export with no code and so no log
/// line, was deleted rather than moved.
const MODULES: &[&str] = &[
    "oxy_server::router",
    "oxy_server::router::entry",
    "oxy_server::router::global",
    "oxy_server::router::openapi",
    "oxy_server::router::protected",
    "oxy_server::router::public",
    "oxy_server::router::workspace",
    "oxy_server::router::local_setup",
    "oxy_server::router::middlewares",
    "oxy_server::router::middlewares::api_key_query",
    "oxy_server::router::middlewares::app_grant_scope",
    "oxy_server::router::middlewares::app_publish_token_scope",
    "oxy_server::router::middlewares::local_context",
    "oxy_server::router::middlewares::request_id",
    "oxy_server::router::middlewares::timeout",
    "oxy_server::router::middlewares::token_grant_scope",
    "oxy_server::router::middlewares::token_usage",
    "oxy_server::admin",
    "oxy_server::role_manifest",
    "oxy_server::role_middleware",
    "oxy_server::ide_proxy",
    "oxy_server::auth_provider_check",
];

/// Platform code: an `error` is an event, a `warn` a breadcrumb, no line is
/// dropped, and none of it is the data plane. In particular no moved path
/// carries the `custom_apps` marker (`app_publish_token_scope` and
/// `app_grant_scope` do not), and none falls under a
/// `DATA_PLANE_MODULE_PREFIXES` entry.
#[test]
fn the_router_modules_keep_their_sentry_lines_after_the_lift() {
    for path in MODULES {
        assert_eq!(
            sentry_disposition(path, &Level::ERROR),
            Disposition::Event,
            "{path}"
        );
        assert_eq!(
            sentry_disposition(path, &Level::WARN),
            Disposition::Breadcrumb,
            "{path}"
        );
        assert!(!drop_log(Some(path)), "{path}");
        assert!(!is_data_plane_module(path), "{path}");
        assert!(!path.contains("custom_apps"), "{path}");
    }
}
