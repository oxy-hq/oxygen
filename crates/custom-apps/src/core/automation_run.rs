//! The custom-app automation run's **row**: how a `customer_app_automation_runs`
//! row is closed and begun ([`settle`]), the failure classifier
//! ([`automation_error_to_code`]), whether a row is a preview-mode run's
//! ([`owns_run`]), and closing a preview-mode run's row from its finished
//! preview run ([`preview_settle`]).
//!
//! The handlers (`POST …/procedures/{procedure_id}/runs`, poll, cancel), the
//! queued executor that drives a run and the TTL sweep are
//! `oxy-api-custom-apps`' `automation_run`. A preview-mode run's row is settled
//! from its finished preview run by [`preview_settle`], which the global
//! driver runs right after the workspace-preview sweep
//! (`oxy_previews::queue::sweep`), in the same tick it marks the preview run
//! finished; it closes the row through this state
//! machine, which is one thing whichever side writes it. Down from `oxy-app`'s
//! `server::api::projects::automation_run` (2026-11-22), re-exported there and
//! at the prelude's `automation_runs` until decompose R1 deleted both.
//!
//! **Sentry:** this path carries the `custom_apps` marker only because of the
//! crate it lives in. `oxy_telemetry::sentry_filter` exempts it from the marker
//! and lists it as data plane, so its lines are classified as they were under
//! `oxy_app::server::api::projects`: an issue at `error`, shaped in Sentry Logs.

use sea_orm::{DatabaseConnection, EntityTrait};
use tracing::warn;
use uuid::Uuid;

pub mod preview_settle;
pub mod settle;

/// Best-effort categorization of automation-runner failures, from the error's
/// text alone (an `agentic_pipeline::automation_run::AutomationRunError`
/// today). It takes anything displayable so this crate names no runtime type
/// (domain R7).
pub fn automation_error_to_code(e: &(impl std::fmt::Display + ?Sized)) -> (&'static str, String) {
    let msg = e.to_string();
    let lower = msg.to_lowercase();
    let code = if lower.contains("agent")
        && (lower.contains("not configured") || lower.contains("inlineagentrunner"))
    {
        "automation_requires_agent_runner"
    } else if lower.contains("rate limit") {
        "automation_rate_limited"
    } else if lower.contains("timeout") || lower.contains("timed out") {
        "automation_run_timeout"
    } else if lower.contains("connect") || lower.contains("connection") {
        "automation_warehouse_unreachable"
    } else {
        "automation_run_failed"
    };
    (code, msg)
}

/// Whether `run_id` is a preview-mode run's poll row: its run is a workspace
/// preview run, which `oxy-app`'s preview settle (`settle_custom_app_runs`)
/// settles from the preview's outcome. The orphan reconcile (`settle::reconcile_abandoned`) leaves such a
/// row alone. A lookup that fails reads as owned, so a row is never closed on
/// a database error.
pub async fn owns_run(db: &DatabaseConnection, run_id: Uuid) -> bool {
    match entity::workspace_preview_runs::Entity::find_by_id(run_id.to_string())
        .one(db)
        .await
    {
        Ok(row) => row.is_some(),
        Err(e) => {
            warn!(%run_id, error = %e, "preview ownership lookup failed");
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_error_classifies_known_patterns() {
        let cases = [
            (
                "connection refused to warehouse",
                "automation_warehouse_unreachable",
            ),
            ("OpenAI returned rate limit", "automation_rate_limited"),
            ("query timed out", "automation_run_timeout"),
            (
                "InlineAgentRunner not configured",
                "automation_requires_agent_runner",
            ),
            ("something else entirely", "automation_run_failed"),
        ];
        for (msg, want) in cases {
            // The real error type the executor classifies (a dev-dependency).
            let e = agentic_runtime::automation_run::AutomationRunError::Inline(msg.to_string());
            let (code, _) = automation_error_to_code(&e);
            assert_eq!(code, want, "for message {msg:?}");
        }
    }
}

/// This module's lines are kept in Sentry and shaped as data plane, although
/// its path carries the `custom_apps` marker that drops every other line of
/// the crate (`oxy_telemetry::sentry_filter`'s `CUSTOM_APPS_MARKER_EXEMPT` and
/// `DATA_PLANE_MODULE_PREFIXES`). Both name this module by path, so a move
/// (CA0 put it under `core`) silently drops its lines unless the constants
/// follow. Fed the real `module_path!()`, this fails where they do not.
#[cfg(test)]
mod sentry_class_pin {
    use oxy_telemetry::sentry_filter::{
        Disposition, drop_log, is_data_plane_module, sentry_disposition,
    };
    use tracing::Level;

    #[test]
    fn the_automation_run_rows_lines_keep_their_sentry_class_at_its_real_path() {
        let child = module_path!();
        let (module, _) = child.rsplit_once("::").expect("a nested module path");
        assert!(module.ends_with("::automation_run"), "{module}");
        for path in [module, child] {
            assert_eq!(
                sentry_disposition(path, &Level::ERROR),
                Disposition::Event,
                "{path}"
            );
            assert_eq!(
                sentry_disposition(path, &Level::WARN),
                Disposition::Breadcrumb,
                "{path}"
            );
            assert!(!drop_log(Some(path)), "{path}");
            assert!(is_data_plane_module(path), "{path}");
        }
    }
}
