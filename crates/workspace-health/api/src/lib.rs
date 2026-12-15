//! Workspace health's HTTP surface and the live half of its evaluation.
//!
//! # The crate
//!
//! A sibling surface crate (`internal-docs/domain-boundaries.md`), moved out of
//! `oxy-app`'s `server::api::admin::workspace_health` with its paths, roles and
//! guards unchanged. The domain — the evaluator, the reconcile and smoke
//! verdicts, alerting, history, the rollup and the eval pass itself — is
//! `oxy-workspace-health`, which does not depend on `oxy-app`. What is here is
//! what does:
//!
//! - [`admin_sections`] rides `SurfaceSeams::admin`: the console's routes under
//!   `/api/admin`, behind `PlatformOperate` exactly as they were in `oxy-app`.
//!   FleetOk — they read and enqueue in Postgres and touch no disk.
//! - [`tasks`] rides `SurfaceSeams::tasks`: the `health_eval_workspace`
//!   executor, a kind `oxy-app` queues (the schedule tick, "Re-evaluate", "Run
//!   now") and refuses to start without.
//! - The live runners, [`reconcile_runner::LiveReconcileRunner`] and
//!   [`smoke::LiveSmokeRunner`], build the workspace's project context
//!   (`oxy_workspace_runtime`) and fill the domain's
//!   `ReconcileRunner` / `SmokeRunner` seams.
//! - [`slack_alerts::SlackAlertPoster`], the adapter for the domain's
//!   `AlertPoster` port, which `oxy-server` builds and hands to the executor.
//! - [`app_availability::ObservabilityAvailability`], the adapter for the
//!   domain's `AppAvailabilityReader` port, over the observability store.

// The live runners' futures nest deep enough to need it, as `oxy-app`'s do.
#![recursion_limit = "256"]

use axum::Router;
use axum::routing::{get, post};
use oxy_surface_core::seams::AdminSection;
use oxy_workspace_health::eval_pass::EvalRunners;
use oxy_workspace_health::ports::AlertPoster;
use sea_orm::{DatabaseConnection, DatabaseTransaction};

pub mod app_availability;
pub mod compiled_config;
pub mod executor;
pub mod handlers;
pub mod ports;
pub mod reconcile_runner;
pub mod slack_alerts;
pub mod smoke;

/// The staff console's workspace-health section, mounted under `/api/admin`
/// through the admin seam behind `PlatformOperate` — the capability it had in
/// `oxy-app`. No route declarations: the console is FleetOk wholesale.
pub fn admin_sections(queue: EvalQueue) -> Vec<AdminSection> {
    vec![AdminSection {
        capability: oxy_authz::Action::PlatformOperate,
        reach: oxy_surface_core::seams::SectionReach::PerOrg,
        // Lifted into the console's tree over the one state its routes read:
        // the queue the eval trigger enqueues on.
        routes: admin_routes().with_state(queue),
        decls: Vec::new(),
    }]
}

/// The queue the eval trigger enqueues on: the kernel `TaskQueue` port, on the
/// trigger's transaction. `oxy-server` wires its adapter (ac1f-5), so this
/// surface names no queue code.
pub type EvalQueue = std::sync::Arc<dyn agentic_core::task_queue::TaskQueue<DatabaseTransaction>>;

/// Relative to `/admin`. Its own function so the route catalog can seed it.
///
/// Its one router state is the [`EvalQueue`] (domain S1: it never names
/// `AppState`).
pub fn admin_routes() -> Router<EvalQueue> {
    Router::new()
        .route("/workspace-health", get(handlers::list_workspace_health))
        .route(
            "/workspace-health/{workspace_id}/eval",
            post(handlers::trigger_workspace_health_eval),
        )
        .route(
            "/workspace-health/{workspace_id}/history",
            get(handlers::workspace_health_history),
        )
}

// The task kind this surface runs (one workspace's health eval) is registered
// by `oxy-server`'s `build_custom_task_registry` itself since depth agentic-4
// B2, not handed in as a `TaskSeam`: its executor
// (`executor::HealthEvalTaskExecutor`) needs the analytics driver port, which a
// seam cannot carry (`TaskDeps` is `oxy-surface-core`'s and names no port).

/// What a live eval is built from, beside the database: the ports `oxy-server`
/// hands the executor. Grouped so [`run_eval_pass_single`] stays a
/// four-argument call.
#[derive(Clone)]
pub struct LiveEvalPorts {
    /// What the eval's workspace context is opened through (domain S3-3;
    /// `oxy-server`'s adapter over the workspace runtime).
    pub workspaces: std::sync::Arc<dyn ports::HealthWorkspaces>,
    /// What the smoke test's agent probe runs on (depth agentic-4, B2).
    pub analytics: smoke::Analytics,
    /// Delivers the ops alert (domain phase, wave D).
    pub alerts: std::sync::Arc<dyn AlertPoster>,
    /// The compiled `config.yml` read the eval's config check goes through
    /// (domain S2-f).
    pub revisions: std::sync::Arc<dyn oxy_compile::CompiledRevisions>,
}

/// One workspace's eval with the live runners: the domain's
/// [`oxy_workspace_health::eval_pass::run_eval_pass_single`], handed the
/// runners that build the workspace's project context and the alert port.
pub async fn run_eval_pass_single(
    db: &DatabaseConnection,
    workspace_id: uuid::Uuid,
    force_smoke: bool,
    ports: &LiveEvalPorts,
) -> Result<String, String> {
    let now = chrono::Utc::now();
    let reconcile = reconcile_runner::LiveReconcileRunner::from_env(now)
        .with_db(db.clone(), ports.workspaces.clone());
    let smoke = smoke::LiveSmokeRunner::from_env().with_db(
        db.clone(),
        ports.workspaces.clone(),
        ports.analytics.clone(),
    );
    let runners = EvalRunners {
        reconcile: &reconcile,
        smoke: &smoke,
        config: &compiled_config::RevisionsCompiledConfig(ports.revisions.as_ref()),
        alerts: ports.alerts.as_ref(),
        availability: &app_availability::ObservabilityAvailability,
        admin_base_url: oxy_host_dispatch::custom_apps_host_dispatch::admin_base_url(),
        now,
    };
    oxy_workspace_health::eval_pass::run_eval_pass_single(db, workspace_id, force_smoke, runners)
        .await
}

/// The shared in-source DB harness (`oxy_test_utils::db`), as `oxy-workspace-health` takes it.
#[cfg(test)]
mod test_support {
    pub(crate) use oxy_test_utils::db::SKIP_MSG;

    /// [`oxy_test_utils::db::test_db`] with the runtime migrator.
    pub(crate) async fn test_db() -> Option<sea_orm::DatabaseConnection> {
        oxy_test_utils::db::test_db::<agentic_runtime::migration::RuntimeMigrator>().await
    }
}

#[cfg(test)]
mod tests {
    /// The kind string is the persisted task-queue contract, and `oxy-surface-core`
    /// names it by string (`HEALTH_TASK_KINDS`), since it cannot name this
    /// crate's constant. `oxy-server` registers the executor under it.
    #[test]
    fn the_task_kind_is_the_one_oxy_app_core_names() {
        assert_eq!(
            [super::executor::HEALTH_EVAL_KIND],
            oxy_surface_core::seams::HEALTH_TASK_KINDS
        );
    }
}

// The adapter below names this crate by its external name, as `oxy-server`
// does; inside the crate's own tests that name must resolve to `crate`.
#[cfg(test)]
extern crate self as oxy_api_workspace_health;
#[cfg(test)]
#[path = "../../../server/src/surface_contexts/health.rs"]
// The real context adapter (domain S3-3), as `oxy-server` wires it.
mod health_workspaces;
#[cfg(test)]
#[path = "../../../tooling/test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[cfg(test)]
#[path = "../../../tooling/test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[cfg(test)]
#[path = "../../../tooling/test-utils/harness/open_llm_gate.rs"]
mod open_llm_gate;
#[cfg(test)]
#[path = "../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;
