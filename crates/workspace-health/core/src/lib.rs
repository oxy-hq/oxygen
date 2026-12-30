//! Workspace health — the cross-tenant rollup staff read in the admin console,
//! and the evaluation that produces it.
//!
//! `evaluator` is pure (signal counts -> status); `queries` gathers signals
//! from shared Postgres; `alert` decides what is worth telling Slack — status
//! transitions, plus a recurring reminder for as long as a workspace stays
//! unhealthy — and pushes it. `history` keeps each status change, which the
//! state row overwrites. `eval_pass` runs one workspace's evaluation end to end,
//! and `rollup` is the read the console serves.
//!
//! # The crate
//!
//! The domain half of a two-crate extraction from `oxy-app`'s
//! `server::api::admin::workspace_health` (`internal-docs/domain-boundaries.md`).
//! It never depends on `oxy-app`: the two things that need it — the live
//! reconcile and smoke runners, which build a workspace's project context — are
//! the [`reconcile::ReconcileRunner`] and [`smoke::SmokeRunner`] seams, filled
//! by `oxy-api-workspace-health`, which also owns the admin routes and the
//! `health_eval_workspace` task executor. It does not depend on `oxy-surface-core`
//! either: the compiled `config.yml` read is the [`ports::CompiledConfigReader`]
//! port, and the admin base URL the Slack links use is handed in with the
//! runners. The partner console reads
//! [`rollup::health_rollup`] through its own `HealthRollup` port, which
//! `oxy-server` implements over it.

// The release build overflows rustc's default (128) computing the layout of
// `eval_pass::eval_and_persist`'s future. 256 is what rustc suggests, and what
// `oxy-api-workspace-health` and the other surface crates carry.
#![recursion_limit = "256"]

pub mod alert;
pub mod app_availability;
pub mod eval_pass;
pub mod evaluator;
pub mod history;
pub mod ports;
pub mod queries;
pub mod reconcile;
pub mod rollup;
mod scan_failures;
pub mod smoke;

pub use rollup::{SignalsRow, WorkspaceHealthResponse, WorkspaceHealthRow, health_rollup};

/// The shared in-source DB harness (`oxy_test_utils::db`), so these tests migrate
/// and lock the shared test database exactly the way `oxy-app`'s own do.
#[cfg(test)]
mod test_support {
    pub(crate) use oxy_test_utils::db::SKIP_MSG;

    /// [`oxy_test_utils::db::test_db`] with the runtime migrator.
    pub(crate) async fn test_db() -> Option<sea_orm::DatabaseConnection> {
        oxy_test_utils::db::test_db::<agentic_runtime::migration::RuntimeMigrator>().await
    }
}
