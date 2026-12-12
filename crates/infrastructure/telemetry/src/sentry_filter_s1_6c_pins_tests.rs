//! Sentry classification pins for domain S1-6c, 2026-12-04: `AppState`,
//! `BareAppStateParts`, `bare_app_state` and the `FromRef<AppState>` impls
//! went out of `oxy_surface_core::{app_state, sub_states}` into
//! `oxy_server::app_state`. Beside `sentry_filter.rs` rather than inside it:
//! that file is over its size budget, and these tests read only its public
//! API.
//!
//! The new path must classify exactly as the old ones did on main: kept, an
//! issue at ERROR, not the data plane.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

#[test]
fn the_app_state_keeps_its_sentry_lines_after_the_move() {
    for old in [
        "oxy_surface_core::app_state",
        "oxy_surface_core::sub_states",
    ] {
        let new = "oxy_server::app_state";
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
