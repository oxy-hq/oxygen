//! Sentry classification pins for domain R1, 2026-12-01: the agentic runtime's
//! vocabulary (what a run asks of its host, who it runs for, the preview it
//! runs in, the airway start request, the preagg cycle's events and the
//! customer-run predicate) went down from `agentic-runtime` into the kernel
//! crate `agentic-core`. Beside `sentry_filter.rs` rather than inside it: that
//! file is over its size budget, and these tests read only its public API.
//!
//! None of these modules writes a log line today; they are types, traits and
//! pure functions. The pins hold the classification still for the day one
//! does: platform code at both paths, kept, and not the data plane.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// The moved modules, old path then new.
fn moved_modules() -> [(&'static str, &'static str); 8] {
    [
        (
            "agentic_runtime::airway_request",
            "agentic_core::airway_request",
        ),
        (
            "agentic_runtime::customer_runs",
            "agentic_core::customer_runs",
        ),
        (
            "agentic_runtime::preagg_event",
            "agentic_core::preagg_event",
        ),
        (
            "agentic_runtime::preview_names",
            "agentic_core::preview_names",
        ),
        (
            "agentic_runtime::preview_scope",
            "agentic_core::preview_scope",
        ),
        ("agentic_runtime::requester", "agentic_core::requester"),
        ("agentic_runtime::step_review", "agentic_core::step_review"),
        (
            "agentic_runtime::workspace_host",
            "agentic_core::workspace_host",
        ),
    ]
}

/// Kept at both paths (an `error` is an event, nothing is dropped) and not the
/// data plane.
#[test]
fn the_r1_modules_keep_their_sentry_lines_after_moving() {
    for (old, new) in moved_modules() {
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
}

/// Every level classifies the same at the new path as at the old one.
#[test]
fn the_r1_modules_classify_alike_at_every_level() {
    for (old, new) in moved_modules() {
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
}
