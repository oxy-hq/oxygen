//! Sentry classification pins for `oxy serve`'s boot jobs, which left
//! `oxy-app`'s `api_router` (`server::router::entry`) for `oxy-server`'s
//! `commands::serve_background` in decompose BL-W (2026-11-23). Beside
//! `sentry_filter.rs` rather than inside it: that file is over its size
//! budget, and these tests read only its public API.
//!
//! The new path read `oxy::commands::serve_background` in the binary and reads
//! `oxy_server::commands::serve_background` since decompose LT gave the crate a
//! library (`sentry_filter_lt_pins_tests` pins the two alike). Neither may read
//! as the data plane (`oxy::connector`) or as custom-app code
//! (`oxy::app_function`).

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// The module path of the boot section's one log line (the `--no-workers`
/// notice). Every job it starts logs from its own module, which the move does
/// not touch.
const MODULE: &str = "oxy_server::commands::serve_background";

/// Platform code: kept (an `error` is an event, nothing is dropped) and not
/// the data plane.
#[test]
fn the_serve_boot_keeps_its_sentry_lines_after_moving_up() {
    assert_eq!(
        sentry_disposition(MODULE, &Level::ERROR),
        Disposition::Event
    );
    assert!(!drop_log(Some(MODULE)));
    assert!(!is_data_plane_module(MODULE));
}

/// Every level below ERROR is a breadcrumb, until DEBUG and TRACE, which reach
/// no surface.
#[test]
fn the_serve_boot_classifies_by_level() {
    for (level, expected) in [
        (Level::WARN, Disposition::Breadcrumb),
        (Level::INFO, Disposition::Breadcrumb),
        (Level::DEBUG, Disposition::Drop),
        (Level::TRACE, Disposition::Drop),
    ] {
        assert_eq!(sentry_disposition(MODULE, &level), expected, "at {level}");
    }
}
