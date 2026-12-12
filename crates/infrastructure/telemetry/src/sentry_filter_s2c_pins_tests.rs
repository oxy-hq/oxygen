//! Sentry classification pins for domain S2-c, 2026-12-03: the request link
//! bases (`extract_base_url_from_headers`,
//! `extract_link_base_for_authenticated_request`, `origin_named_by_request`,
//! `pin_org_subdomain_to_app_host`) went out of `oxy_surface_core::session::ops`
//! into `oxy_host_dispatch::link_base`. Beside `sentry_filter.rs` rather than
//! inside it: that file is over its size budget, and these tests read only its
//! public API.
//!
//! The session plumbing is platform code, kept and not the data plane
//! (`the_session_plumbing_keeps_its_sentry_lines_after_the_move`); the link
//! bases classify the same from their new home. The module name carries no
//! `custom_apps` marker, so nothing here is dropped.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

#[test]
fn the_link_bases_keep_their_sentry_lines_after_the_move() {
    for module in [
        "oxy_surface_core::session::ops",
        "oxy_host_dispatch::link_base",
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
