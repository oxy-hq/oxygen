//! Sentry classification pins for depth F2, 2026-11-30: the customer-run
//! predicate (`customer_runs`) went from `oxy-usage-report` down to
//! `agentic-runtime`, beside the `customer_run_sql` it calls, so
//! `oxy-workspace-health` no longer depends on `oxy-usage-report`. Beside
//! `sentry_filter.rs` rather than inside it: that file is over its size budget,
//! and these tests read only its public API.
//!
//! The module writes no log line today; it builds a SQL string. The pins hold
//! the classification still for the day it does: platform code at both paths,
//! kept, and not the data plane.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

const MOVED: (&str, &str) = (
    "oxy_usage_report::customer_runs",
    "agentic_runtime::customer_runs",
);

/// Kept at both paths (an `error` is an event, nothing is dropped) and not the
/// data plane.
#[test]
fn the_f2_module_keeps_its_sentry_lines_after_moving() {
    let (old, new) = MOVED;
    for module in [old, new] {
        assert_eq!(
            sentry_disposition(module, &Level::ERROR),
            Disposition::Event,
            "{module}"
        );
        assert!(!drop_log(Some(module)), "{module}");
        assert!(!is_data_plane_module(module), "{module}");
    }
}

/// Every level classifies the same at the new path as at the old one.
#[test]
fn the_f2_module_classifies_alike_at_every_level() {
    let (old, new) = MOVED;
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
}
