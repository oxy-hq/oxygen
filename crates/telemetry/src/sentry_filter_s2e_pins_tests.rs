//! Sentry classification pins for domain S2-e, 2026-12-03: the task router's
//! listener settings (`listener`) went out of `oxy-surface-core` into `oxy-server`,
//! and chat's delivery-listener seam out of `oxy-api-threads` into
//! `oxy-server`'s `threads_seams`. Beside `sentry_filter.rs` rather than inside
//! it: that file is over its size budget, and these tests read only its public
//! API.

use tracing::Level;

use crate::sentry_filter::{drop_log, is_data_plane_module, sentry_disposition};

const MOVED: [(&str, &str); 2] = [
    ("oxy_surface_core::listener", "oxy_server::listener"),
    ("oxy_api_threads", "oxy_server::threads_seams"),
];

#[test]
fn the_s2e_moves_classify_alike_at_every_level() {
    for (old, new) in MOVED {
        for level in [
            Level::ERROR,
            Level::WARN,
            Level::INFO,
            Level::DEBUG,
            Level::TRACE,
        ] {
            assert_eq!(
                sentry_disposition(old, &level),
                sentry_disposition(new, &level),
                "{old} -> {new} at {level}"
            );
        }
        assert_eq!(drop_log(Some(old)), drop_log(Some(new)), "{old} -> {new}");
        assert_eq!(
            is_data_plane_module(old),
            is_data_plane_module(new),
            "{old} -> {new}"
        );
    }
}
