//! Sentry classification pins for decompose CLI (2026-11-25), which moved the
//! `oxy` CLI's one-shot commands up from `oxy-app`'s `cli` into `oxy-server`'s
//! `cli` (`compile`, `migrate`, `migrate-agents`, the dev `compile` and the
//! one-release stubs, with `SubCommand`, `prepare` and the panic hook), and
//! `managed_connection_resolver` beside them (deleted in domain S7 F8, with the
//! legacy connector that read its hook, so its pair went too). Beside `sentry_filter.rs` rather
//! than inside it: that file is over its size budget, and these tests read
//! only its public API.
//!
//! The library logs as `oxy_server::…`, an ident no rule shares with core's
//! `oxy::…`, so nothing moved here can read as `oxy::connector` or
//! `oxy::app_function`. Every moved module is listed at its live path.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// Every module the move touched that still exists (the one-release stubs' six
/// modules were deleted 2026-11-26, so they went with them).
const MODULES: &[&str] = &[
    "oxy_server::cli",
    "oxy_server::cli::commands",
    "oxy_server::cli::commands::compile",
    "oxy_server::cli::commands::dev",
    "oxy_server::cli::commands::migrate",
    "oxy_server::cli::commands::migrate_agents",
    "oxy_server::cli::commands::migrate_agents::refs",
    "oxy_server::cli::commands::migrate_agents::report",
    "oxy_server::cli::commands::migrate_agents::translate",
];

/// Platform code: an `error` is an event, a `warn` a breadcrumb, no line is
/// dropped, and none of it is the data plane. No moved path carries the
/// `custom_apps` marker, and none falls under a `DATA_PLANE_MODULE_PREFIXES`
/// entry.
#[test]
fn the_cli_modules_keep_their_sentry_lines_after_the_move() {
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
