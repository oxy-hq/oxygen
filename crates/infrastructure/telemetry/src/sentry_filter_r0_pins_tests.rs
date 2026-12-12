//! Sentry classification pins for the router seams, which went down from
//! `oxy-app` into `oxy-surface-core` in decompose R0 (2026-11-23). Beside
//! `sentry_filter.rs` rather than inside it: that file is over its size
//! budget, and these tests read only its public API.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// The module path of the one module R0 moved that logs under its module
/// path: `install_global_ticks`'s `warn!` on a second, different tick list.
/// (The tick runner's `info!` names `target: "global_tick"`, which the move
/// does not touch; `bare_app_state` and the driver's interval const log
/// nothing.)
const MODULE: &str = "oxy_surface_core::seams";

/// Platform code: kept (an `error` is an event, nothing is dropped) and not
/// the data plane. The path was never a `DATA_PLANE_MODULE_PREFIXES` entry and
/// does not carry the `custom_apps` marker.
#[test]
fn the_r0_seams_keep_their_sentry_lines_after_moving_down() {
    assert_eq!(
        sentry_disposition(MODULE, &Level::ERROR),
        Disposition::Event
    );
    assert_eq!(
        sentry_disposition(MODULE, &Level::WARN),
        Disposition::Breadcrumb
    );
    assert!(!drop_log(Some(MODULE)));
    assert!(!is_data_plane_module(MODULE));
}
