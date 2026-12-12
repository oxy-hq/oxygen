//! Sentry classification pins for domain S1-6b, 2026-12-03: the pod-typed
//! router (`role_router`) and its two states (`IdeState`, `FleetState`) went
//! out of `oxy_surface_core::pods` into `oxy_server::router::{role_router,
//! pod_state}`, and `ObservabilityHandle` out of `oxy_surface_core::sub_states`
//! into `oxy_observability::global`. Beside `sentry_filter.rs` rather than
//! inside it: that file is over its size budget, and these tests read only its
//! public API.
//!
//! Each new path must classify exactly as its old one did on main: kept, an
//! issue at ERROR, not the data plane.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

#[test]
fn the_pod_router_and_observability_handle_keep_their_sentry_lines_after_the_move() {
    for (new, old) in [
        (
            "oxy_server::router::role_router",
            "oxy_surface_core::pods::role_router",
        ),
        ("oxy_server::router::pod_state", "oxy_surface_core::pods"),
        ("oxy_observability::global", "oxy_surface_core::sub_states"),
    ] {
        for level in [Level::ERROR, Level::WARN, Level::INFO] {
            assert_eq!(
                sentry_disposition(new, &level),
                sentry_disposition(old, &level),
                "{new} at {level} classifies unlike {old}"
            );
        }
        assert_eq!(
            sentry_disposition(new, &Level::ERROR),
            Disposition::Event,
            "{new}"
        );
        assert_eq!(drop_log(Some(new)), drop_log(Some(old)), "{new}");
        assert!(!drop_log(Some(new)), "{new}");
        assert_eq!(
            is_data_plane_module(new),
            is_data_plane_module(old),
            "{new}"
        );
        assert!(!is_data_plane_module(new), "{new}");
    }
}
