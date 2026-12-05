//! Sentry classification pins for domain S2-f3, 2026-12-04: the pod
//! servability rule went out of `oxy_surface_core::pods::servability` into
//! `oxy_compile::pod_servability`. Beside `sentry_filter.rs` rather than inside
//! it: that file is over its size budget, and these tests read only its public
//! API.
//!
//! The new path must classify exactly as the old one did on main: kept, an
//! issue at ERROR, not the data plane.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

#[test]
fn pod_servability_keeps_its_sentry_lines_after_the_move() {
    let (new, old) = (
        "oxy_compile::pod_servability",
        "oxy_surface_core::pods::servability",
    );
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
