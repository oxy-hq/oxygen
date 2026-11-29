//! Sentry classification pins for the preview read-only table, which went
//! down from `oxy-app`'s `server::previews::read_only` into `oxy-previews`
//! in decompose P2 (2026-11-22), and on to
//! `oxy_workspace_runtime::request::preview_read_only` in depth E4. Beside `sentry_filter.rs` rather than inside
//! it: that file is over its size budget, and these tests read only its
//! public API.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// Kept and not the data plane, at its old paths and its home since depth E4
/// (2026-11-29), beside the axum adapter in the workspace runtime.
#[test]
fn the_preview_read_only_table_keeps_its_sentry_line_after_moving_down() {
    for module in [
        "oxy_app::server::previews::read_only",
        "oxy_previews::read_only",
        "oxy_workspace_runtime::request::preview_read_only",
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
