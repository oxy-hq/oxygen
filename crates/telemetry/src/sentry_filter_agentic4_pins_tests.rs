//! Sentry classification pins for depth agentic-4 A1, 2026-11-30: the platform
//! handle (`ProjectContext`, `PlatformContext`, `RunPlatformResolver`) went
//! from `agentic_pipeline::platform` into the new `agentic-ports` crate, as
//! `agentic_ports::platform`. Beside `sentry_filter.rs` rather than inside it:
//! that file is over its size budget, and these tests read only its public API.
//!
//! The moved code logs one line today, `build_llm_client`'s Azure warnings.
//! No prefix names either crate, so both paths are kept and are not the data
//! plane; the pins hold that still for the day a rule names one of them. What
//! stayed in pipeline (`platform::preview`, the recovery loops' resolver
//! warning) is pinned at its unchanged path too.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// The moved modules' old and new module paths.
fn moved_modules() -> [(&'static str, &'static str); 3] {
    [
        ("agentic_pipeline::platform", "agentic_ports::platform"),
        (
            "agentic_pipeline::platform",
            "agentic_ports::platform::project_context",
        ),
        (
            "agentic_pipeline::platform::preview",
            "agentic_ports::platform::resolver",
        ),
    ]
}

/// Kept at both paths (an `error` is an event, nothing is dropped) and not the
/// data plane. Neither path carries the `custom_apps` marker.
#[test]
fn the_agentic4_a1_modules_keep_their_sentry_lines_after_moving() {
    for (old, new) in moved_modules() {
        for module in [old, new, "agentic_pipeline::platform::as_workspace"] {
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
fn the_agentic4_a1_modules_classify_alike_at_every_level() {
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
