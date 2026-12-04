//! Sentry classification pins for domain S7-4b (2026-12-04), which moved the
//! process's local-directory DuckDB pool and its checkouts out of
//! `oxy::connector::{duckdb, duckdb_pool}` into
//! `agentic_connector::local_duckdb_pool::{checkout, pool}`.
//!
//! The classification does not change: both `oxy::connector` and
//! `agentic_connector` are `DATA_PLANE_MODULE_PREFIXES` rows, so a pool line
//! (it can name a dataset directory and a driver error) is shaped at the old
//! path and the new one alike. These pins make a later edit to either row,
//! or another move of the pool, turn red rather than silently unshape it.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// Kept (an `error` is an event, the log not dropped) and the data plane, at
/// the old paths and the new ones.
#[test]
fn the_local_duckdb_pool_stays_the_data_plane_after_the_move() {
    for module in [
        // The old paths, as they classified on main.
        "oxy::connector::duckdb",
        "oxy::connector::duckdb_pool",
        // The new ones.
        "agentic_connector::local_duckdb_pool",
        "agentic_connector::local_duckdb_pool::checkout",
        "agentic_connector::local_duckdb_pool::pool",
    ] {
        assert_eq!(
            sentry_disposition(module, &Level::ERROR),
            Disposition::Event,
            "{module}"
        );
        assert!(!drop_log(Some(module)), "{module}");
        assert!(is_data_plane_module(module), "{module}");
    }
}
