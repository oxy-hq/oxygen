//! Sentry classification pins for domain R5, 2026-12-02: `agentic-ports`
//! dissolved. Its platform handle, driver ports and run blocks went to
//! `agentic-runtime` at the same module names; its sea-orm-free vocabulary to
//! `agentic-core`; the one-shot completer and `build_llm_client` to
//! `agentic-llm`. The workspace's semantic contract went from
//! `agentic-semantic` into `oxy_airlayer_compat::workspace_semantic`. Beside
//! `sentry_filter.rs` rather than inside it: that file is over its size budget,
//! and these tests read only its public API.
//!
//! What logs today: `build_llm_client`'s Azure warnings, the drive policy's,
//! the queued answer's, and the queued run's admission and heartbeat lines.
//! The pins hold every moved module classified at its new path as at its old,
//! with one exception: the contracts that left a data-plane prefix (the
//! semantic contract from `agentic_semantic`, the connector config from
//! `agentic_connector`). They are traits and types only and write no log line
//! (no `tracing` call in `oxy_airlayer_compat::workspace_semantic` or
//! `agentic_core::connector::{config, project}`); the pin holds that
//! classification so a line added there is a decision, not an accident.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// The moved modules, old path then new.
fn moved_modules() -> Vec<(&'static str, &'static str)> {
    let mut moved: Vec<(&'static str, &'static str)> = [
        "airway",
        "airway::backfill",
        "airway::preview",
        "app_function_queue",
        "automation_request",
        "automation_seed",
        "drive_policy",
        "drivers",
        "errors",
        "eval_memory",
        "function_schedule",
        "platform",
        "platform::project_context",
        "platform::resolver",
        "queued_answer",
        "queued_run",
        "queued_run::admission",
        "queued_run::heartbeat",
        "queued_run::memory_merge",
        "queued_run::queue",
        "queued_run::sequence",
        "queued_run::stamp",
        "retry",
        "run_metadata",
        "usage",
    ]
    .iter()
    .map(|m| {
        let old: &'static str = Box::leak(format!("agentic_ports::{m}").into_boxed_str());
        let new: &'static str = Box::leak(format!("agentic_runtime::{m}").into_boxed_str());
        (old, new)
    })
    .collect();
    moved.extend([
        ("agentic_ports::airway::reset", "agentic_core::airway_reset"),
        (
            "agentic_ports::app_function_task",
            "agentic_core::app_function_task",
        ),
        (
            "agentic_ports::automation_runs",
            "agentic_core::automation_runs",
        ),
        (
            "agentic_ports::schedule_fire",
            "agentic_core::schedule_fire",
        ),
        (
            "agentic_ports::thinking_mode",
            "agentic_core::thinking_mode",
        ),
        ("agentic_ports::one_shot", "agentic_llm::one_shot"),
        (
            "agentic_ports::one_shot::images",
            "agentic_llm::one_shot::images",
        ),
        ("agentic_ports::platform", "agentic_llm::model_client"),
        ("agentic_ports::usage", "agentic_pipeline::usage"),
    ]);
    moved
}

/// The contracts that left a data-plane prefix, old path (the data plane, by
/// the `agentic_semantic` or `agentic_connector` prefix) then new (no prefix).
fn moved_semantic_contract() -> [(&'static str, &'static str); 7] {
    [
        // The connector config and the `ProjectConnectors` piece: off the
        // `agentic_connector` prefix into the kernel, types and a trait only.
        (
            "agentic_connector::config",
            "agentic_core::connector::config",
        ),
        (
            "agentic_connector::project",
            "agentic_core::connector::project",
        ),
        (
            "agentic_semantic::workspace",
            "oxy_airlayer_compat::workspace_semantic::workspace",
        ),
        (
            "agentic_semantic::metric_workspace",
            "oxy_airlayer_compat::workspace_semantic::metric_workspace",
        ),
        (
            "agentic_semantic::metric_sink",
            "oxy_airlayer_compat::workspace_semantic::metric_sink",
        ),
        (
            "agentic_semantic::refresh_key_cache",
            "oxy_airlayer_compat::workspace_semantic::refresh_key_cache",
        ),
        (
            "agentic_semantic::compile",
            "oxy_airlayer_compat::workspace_semantic::preagg_context",
        ),
    ]
}

/// Kept at both paths (an `error` is an event, nothing is dropped) and not the
/// data plane.
#[test]
fn the_r5_modules_keep_their_sentry_lines_after_moving() {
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

/// The semantic contract left the data-plane prefix; it logs nothing, and an
/// `error` at its new path is still an event.
#[test]
fn the_r5_semantic_contract_is_classified_by_its_new_crate() {
    for (old, new) in moved_semantic_contract() {
        assert!(is_data_plane_module(old), "{old}");
        assert!(!is_data_plane_module(new), "{new}");
        assert_eq!(
            sentry_disposition(new, &Level::ERROR),
            Disposition::Event,
            "{new}"
        );
    }
}

/// Every level classifies the same at the new path as at the old one.
#[test]
fn the_r5_modules_classify_alike_at_every_level() {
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
