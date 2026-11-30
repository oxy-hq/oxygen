//! Sentry classification pins for depth agentic-4 A1, A2 and B1, 2026-11-30: the platform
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
fn moved_modules() -> Vec<(&'static str, &'static str)> {
    let mut moved = vec![
        ("agentic_pipeline::platform", "agentic_ports::platform"),
        (
            "agentic_pipeline::platform",
            "agentic_ports::platform::project_context",
        ),
        (
            "agentic_pipeline::platform::preview",
            "agentic_ports::platform::resolver",
        ),
    ];
    // A2 (2026-11-30): the run vocabulary and the domain-free run behaviour.
    // None of them logs today; the pins hold them kept for the day one does.
    moved.extend([
        (
            "agentic_pipeline::app_function_task",
            "agentic_ports::app_function_task",
        ),
        (
            "agentic_pipeline::automation_seed",
            "agentic_ports::automation_seed",
        ),
        (
            "agentic_pipeline::drive_policy",
            "agentic_ports::drive_policy",
        ),
        (
            "agentic_pipeline::function_schedule",
            "agentic_ports::function_schedule",
        ),
        ("agentic_pipeline::one_shot", "agentic_ports::one_shot"),
        (
            "agentic_pipeline::one_shot::images",
            "agentic_ports::one_shot::images",
        ),
        (
            "agentic_pipeline::queued_answer",
            "agentic_ports::queued_answer",
        ),
        (
            "agentic_pipeline::run_metadata",
            "agentic_ports::run_metadata",
        ),
        ("agentic_pipeline::usage", "agentic_ports::usage"),
        // Pieces of pipeline files, not whole modules.
        ("agentic_pipeline", "agentic_ports::errors"),
        ("agentic_pipeline", "agentic_ports::thinking_mode"),
        (
            "agentic_pipeline::automation_run",
            "agentic_ports::automation_request",
        ),
        // A2's scheduler half. These log: the workspace-removal cleanup's
        // `info!`/`warn!` (no target, so the module path is what barrier 2
        // reads) and the fire bookkeeping's `warn!(target: "scheduler")`.
        (
            "agentic_pipeline::scheduler",
            "agentic_runtime::schedules::crud",
        ),
        (
            "agentic_pipeline::scheduler",
            "agentic_runtime::schedules::enqueue",
        ),
        (
            "agentic_pipeline::scheduler",
            "agentic_ports::app_function_queue",
        ),
    ]);
    // B1 (2026-11-30): the driver ports' vocabulary, out of pipeline files.
    // None of it logs today.
    moved.extend([
        ("agentic_pipeline::airway_run", "agentic_ports::airway"),
        ("agentic_pipeline::executor", "agentic_ports::airway"),
        ("agentic_pipeline::executor", "agentic_ports::airway::reset"),
        (
            "agentic_pipeline::backfill",
            "agentic_ports::airway::backfill",
        ),
        (
            "agentic_pipeline::backfill_task",
            "agentic_ports::airway::backfill",
        ),
        (
            "agentic_pipeline::automation_run",
            "agentic_ports::automation_runs",
        ),
        ("agentic_pipeline::retry", "agentic_ports::retry"),
        (
            "agentic_pipeline::scheduler",
            "agentic_ports::schedule_fire",
        ),
        (
            "agentic_pipeline::queued_run",
            "agentic_ports::queued_run::queue",
        ),
        (
            "agentic_pipeline::queued_run::memory_merge",
            "agentic_ports::queued_run::memory_merge",
        ),
        (
            "agentic_pipeline::react_memory",
            "agentic_ports::eval_memory",
        ),
        ("agentic_pipeline", "agentic_ports::drivers"),
    ]);
    moved
}

/// B1's new modules: the driver ports, their one implementation, and the
/// root's wiring. None logs today (each delegates to a function that logs
/// under its own path); pinned kept and off the data plane for the day one
/// does.
const B1_NEW_MODULES: &[&str] = &[
    "agentic_ports::drivers",
    "agentic_ports::drivers::analytics",
    "agentic_ports::drivers::automation",
    "agentic_ports::drivers::airway",
    "agentic_ports::drivers::schedules",
    "agentic_ports::airway::preview",
    "agentic_pipeline::drivers",
    "agentic_pipeline::drivers::analytics",
    "agentic_pipeline::drivers::automation",
    "agentic_pipeline::drivers::airway",
    "agentic_pipeline::drivers::schedules",
    "oxy_server::agentic_surface",
];

#[test]
fn the_agentic4_b1_new_modules_are_kept_and_not_the_data_plane() {
    for module in B1_NEW_MODULES {
        for level in [Level::ERROR, Level::WARN] {
            assert_eq!(
                sentry_disposition(module, &level),
                sentry_disposition("agentic_pipeline::queued_run", &level),
                "{module} at {level}"
            );
        }
        assert!(!drop_log(Some(module)), "{module}");
        assert!(!is_data_plane_module(module), "{module}");
    }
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
