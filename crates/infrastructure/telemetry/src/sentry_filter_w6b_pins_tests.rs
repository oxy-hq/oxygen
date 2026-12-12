//! Sentry classification pins for the queued analytics run and the driver's
//! context builders, which went down from `oxy-app` into
//! `oxy-workspace-runtime` in decompose W6b (2026-11-23), and for the
//! queued-run sequence, which went on down into `agentic_pipeline::queued_run`
//! in depth E6 (2026-11-29), and into `agentic_ports::queued_run` in depth
//! agentic-4 B0 (2026-11-30). Beside
//! `sentry_filter.rs` rather than inside it: that file is over its size
//! budget, and these tests read only its public API.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// The module path of every module W6b moved, at each home it has had since.
///
/// W6b (2026-11-23) put the queued analytics run and the driver's context
/// builders in `oxy_workspace_runtime`. Depth E6 (PR 3) moved the queued-run
/// sequence on down into the facade (`agentic_pipeline::queued_run`):
/// `attempt`, `Settled` and `beside_the_pipeline`, admission and the heartbeat;
/// `caller`, `chat` and `requester` stayed. Depth agentic-4 (B0, 2026-11-30)
/// moved the sequence, admission and the heartbeat on into `agentic-ports`,
/// over the `ExecutionStamp` port. All three log (`step_aside`'s `info!`, the
/// interrupted run's `warn!`, the failed beat's `warn!`). Pipeline keeps
/// `beside_the_pipeline` and the `attempt` wrapper under its old module, and
/// the stamp's adapter beside them.
fn moved_modules() -> Vec<String> {
    let mut modules: Vec<String> = [
        "oxy_workspace_runtime::queued_analytics",
        "oxy_workspace_runtime::driver_ctx",
        "oxy_workspace_runtime::driver_ctx::worker_ctx",
        "agentic_pipeline::queued_run",
        "agentic_pipeline::queued_run::sequence",
        "agentic_pipeline::queued_run::stamp",
        "agentic_ports::queued_run",
        "agentic_ports::queued_run::stamp",
    ]
    .iter()
    .map(|module| module.to_string())
    .collect();
    for sub in ["admission", "caller", "chat", "heartbeat", "requester"] {
        modules.push(format!("oxy_workspace_runtime::queued_analytics::{sub}"));
    }
    for sub in ["admission", "heartbeat"] {
        modules.push(format!("agentic_pipeline::queued_run::{sub}"));
    }
    for sub in ["sequence", "admission", "heartbeat"] {
        modules.push(format!("agentic_ports::queued_run::{sub}"));
    }
    modules
}

/// Platform code: kept (an `error` is an event, nothing is dropped) and not
/// the data plane, and none carries the `custom_apps` marker. Most of the
/// builders' lines name `target: "recovery"` or `"health_eval"`, which the
/// move does not touch; the rest log under the module path pinned here.
#[test]
fn the_w6b_modules_keep_their_sentry_lines_after_moving_down() {
    for module in &moved_modules() {
        assert_eq!(
            sentry_disposition(module, &Level::ERROR),
            Disposition::Event,
            "{module}"
        );
        assert_eq!(
            sentry_disposition(module, &Level::WARN),
            Disposition::Breadcrumb,
            "{module}"
        );
        assert!(!drop_log(Some(module)), "{module}");
        assert!(!is_data_plane_module(module), "{module}");
    }
}
