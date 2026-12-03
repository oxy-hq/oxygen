//! The root runs restart recovery selects from `agentic_runs`: reads of the
//! run ledger's own table, so they stay with it when the orchestrator leaves
//! for its own crates (domain AC1e).

use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, Condition, DatabaseConnection, DbErr, EntityTrait, QueryFilter};
use uuid::Uuid;

use super::DRIVER_LEASE_TTL_SECS;
use crate::lifecycle::entity::run;

/// Find root runs that are still active (not terminal) for restart recovery.
pub async fn get_active_root_runs(db: &DatabaseConnection) -> Result<Vec<run::Model>, DbErr> {
    run::Entity::find()
        .filter(run::Column::ParentRunId.is_null())
        .filter(run::Column::TaskStatus.is_in([
            "running",
            "suspended_human",
            "waiting_on_child",
            "waiting_on_children",
        ]))
        .all(db)
        .await
}

/// Find root runs that are resumable after a server restart.
///
/// Includes tasks marked `"shutdown"` (graceful shutdown — always resumable)
/// and `"needs_resume"` (crash recovery — best effort).
///
/// Excludes runs a *live* driver already owns: a run is only resumable if it
/// is unleased or its driver lease has gone stale past
/// [`DRIVER_LEASE_TTL_SECS`] (on the database clock). Every driver takes that
/// lease — recovery in `recover_single_run`, a direct drive through
/// [`crate::lifecycle::driver_lease::hold_direct_drive_lease`] — so this is the
/// whole liveness test: a run a peer process is driving right now is never
/// selected, whichever process asks. The flip side is that a driver which died
/// moments ago is still "live" for up to the TTL, which is why the startup
/// pass (`oxy-app`'s `StartupPass::Run`) runs once more after the TTL.
///
/// `workspace_id` — when `Some`, only return runs owned by that workspace.
/// Cloud-mode startup recovery iterates per workspace and passes the
/// current workspace id; local mode passes `None` (the single workspace
/// is identified by the nil UUID and every other row would also be nil).
pub async fn get_resumable_root_runs(
    db: &DatabaseConnection,
    workspace_id: Option<Uuid>,
) -> Result<Vec<run::Model>, DbErr> {
    let mut query = run::Entity::find()
        .filter(run::Column::ParentRunId.is_null())
        .filter(run::Column::TaskStatus.is_in([
            "running",
            "awaiting_input",
            "delegating",
            "needs_resume",
            "shutdown",
        ]))
        .filter(
            Condition::any()
                .add(run::Column::DriverId.is_null())
                .add(run::Column::DriverHeartbeatAt.is_null())
                .add(Expr::cust(format!(
                    "driver_heartbeat_at < now() - make_interval(secs => {DRIVER_LEASE_TTL_SECS})"
                ))),
        );
    if let Some(ws) = workspace_id {
        query = query.filter(run::Column::WorkspaceId.eq(ws));
    }
    query.all(db).await
}
