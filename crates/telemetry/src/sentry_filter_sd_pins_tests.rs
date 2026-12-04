//! Sentry classification pins for decompose SD (2026-11-24), which moved the
//! demo seed (`oxy dev seed`) up from `oxy-app`'s `cli::commands::seed*` into
//! `oxy-server`'s `dev::seed`, with the seed half of `cli::commands::dev`
//! (`handle_seed_command`). Beside `sentry_filter.rs` rather than inside it:
//! that file is over its size budget, and these tests read only its public API.
//!
//! The library logs as `oxy_server::…`, an ident no rule shares with core's
//! `oxy::…`, so nothing moved here can read as `oxy::connector` or
//! `oxy::app_function`. Every moved module is listed at its live path.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// Every module the move touched, at its live path. The files kept their
/// names, so each `seed_*` module sits under `dev::seed`; `seed.rs` itself is
/// `dev::seed::seed`, and the command's dispatch (`handle_seed_command`, out of
/// `cli::commands::dev`) is `dev::seed`.
const MODULES: &[&str] = &[
    "oxy_server::dev::seed",
    "oxy_server::dev::seed::seed",
    "oxy_server::dev::seed::seed_airhouse",
    "oxy_server::dev::seed::seed_compile",
    "oxy_server::dev::seed::seed_llm_keys",
    "oxy_server::dev::seed::seed_org_workspace",
    "oxy_server::dev::seed::seed_partners",
    "oxy_server::dev::seed::seed_platform_grants",
    "oxy_server::dev::seed::seed_threads",
];

/// Platform code: an `error` is an event, a `warn` a breadcrumb, no line is
/// dropped, and none of it is the data plane. No moved path carries the
/// `custom_apps` marker, and none falls under a `DATA_PLANE_MODULE_PREFIXES`
/// entry.
#[test]
fn the_seed_modules_keep_their_sentry_lines_after_the_move() {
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
