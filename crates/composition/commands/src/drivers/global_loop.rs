//! The periodic global-driver loop, and the airway pool's narrower pass.
//!
//! Out of `recovery::spawn_recovery` so what each process runs on every
//! interval is decided in one place, by [`Duties`]: a process that runs the
//! claimed periodic tick (every driver but the airway pool) fires schedules,
//! reconciles and drives each claimed workspace's stranded runs; the airway
//! pool runs only [`stranded_pass`], the stranded-run recovery for the kinds
//! it drives, over every workspace that has one.
//!
//! Why the pool needs its own pass rather than none: an airway run can be left
//! with no queue row at all (`needs_resume` after a crash), and only the
//! stranded selection (`find_stuck_runs`) sees such a run. With
//! `OXY_AIRWAY_POOL=dedicated` every other node declines it at any age, so
//! without this pass it would wait for ever. Why not the claimed tick: its
//! claim hands the pool a workspace's schedules, monitor scans and global
//! ticks for the interval, which is not airway's work, and the general nodes
//! that skip a workspace the pool claimed would skip those too.

use std::collections::HashSet;
use std::sync::Arc;

use agentic_runtime::drive_policy::{DrivePolicy, STRANDED_GRACE_SECS, partition_drivable};
use agentic_runtime::state::RuntimeState;
use sea_orm::{DatabaseConnection, EntityTrait};
use tokio_util::sync::CancellationToken;

use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;

use super::drive_policy::Duties;
use super::host::{DriverHost, RecoverArgs, WorkspaceAt};

/// What the loop runs on, and what it may run.
pub(super) struct LoopDeps {
    pub db: DatabaseConnection,
    pub runtime: Arc<RuntimeState>,
    pub router: Arc<dyn agentic_core::task_router::TaskRouter>,
    pub preagg: PreaggCacheCtx,
    pub host: Arc<dyn DriverHost>,
    pub shutdown: CancellationToken,
    /// This process's one drive policy, as every loop applies it.
    pub policy: DrivePolicy,
    /// What this process starts besides run selection.
    pub duties: Duties,
}

/// Run the periodic loop until shutdown, one pass every
/// `OXY_INPROC_GLOBAL_WORKER_INTERVAL_SECS`.
pub(super) async fn run(deps: LoopDeps) {
    let interval = super::recovery::inproc_global_worker_interval();
    tracing::info!(
        target: "recovery",
        interval_secs = interval.as_secs(),
        mode = "cloud",
        periodic_tick = deps.duties.periodic_tick,
        "in-process global driver loop enabled (OXY_INPROC_GLOBAL_WORKER)"
    );
    // The preview step's run ports, built once for the loop's life.
    let preview_runs = deps.host.preview_runs();
    // The queue the every-loop ticks enqueue through (`TickDeps`, ac1f-5):
    // the durable task queue, which this composition names.
    let task_queue: Arc<dyn agentic_core::task_queue::TaskQueue<sea_orm::DatabaseTransaction>> =
        Arc::new(oxy_airconductor::task_queue::DurableTaskQueue);
    loop {
        tokio::select! {
            _ = deps.shutdown.cancelled() => {
                tracing::info!(target: "recovery", "global driver loop: shutdown");
                break;
            }
            _ = tokio::time::sleep(interval) => {
                let n = pass(&deps).await;
                if n > 0 {
                    tracing::info!(
                        target: "recovery",
                        picked_up = n,
                        "global driver loop: drove scope_owned=false runs"
                    );
                }
                if deps.duties.loop_ticks {
                    // Held workspace-preview runs, and the custom-app runs they ran.
                    super::preview_tick::run(&deps.db, &preview_runs).await;
                    // The surfaces' every-loop ticks (`GlobalTickSeam`s at
                    // `TickPass::EveryLoop`), last, on every pass of this loop
                    // whatever this node claimed: today the weekly custom-app
                    // usage report (`oxy-api-billing`), written once a week and
                    // emailed to the staff who want it. Claimed by a unique row
                    // per week and per address, throttled per process, so every
                    // driver running it writes and sends once between them.
                    oxy_surface_core::seams::run_loop_ticks(
                        &deps.db,
                        &task_queue,
                        chrono::Utc::now(),
                    )
                    .await;
                }
            }
        }
    }
}

/// One pass: the claimed periodic tick, or the stranded pass alone.
///
/// Every eligible node drives this tick — no leader election needed. The work
/// it fans out is already exactly-once across replicas: `tick_schedules` /
/// `tick_monitor_schedules` CAS-advance `next_run_at` (only the replica whose
/// UPDATE hits one row fires — see agentic-pipeline::scheduler), and
/// stranded-run recovery is driver-lease-gated (F1). So N concurrent drivers
/// self-dedupe, which is strictly better HA than a single leader: instant
/// failover, no lease, no SPOF. The only cost is a little redundant polling,
/// which is a cheap indexed query.
async fn pass(deps: &LoopDeps) -> usize {
    if !deps.duties.periodic_tick {
        return stranded_pass(deps).await;
    }
    super::recovery::run_recovery(
        &deps.db,
        deps.runtime.clone(),
        deps.router.clone(),
        true, // periodic tick: stranded runs only (never poach a live interactive run)
        deps.preagg.clone(),
        deps.host.clone(),
        deps.policy,
    )
    .await
}

/// The stranded-run recovery alone, for the kinds this process drives, over
/// every workspace that has a stranded run of one: the airway pool's pass.
///
/// A cheap probe picks the workspaces (`find_stuck_runs` over all of them,
/// split by the policy); the drive itself re-selects per workspace inside
/// `recover_stranded_runs`, which reaps first and applies the same policy
/// before the lease, as the claimed tick does. A workspace whose row is gone
/// or has no path is skipped here: no context can be built for it, and the
/// latency worker retires such runs when they are queued.
pub(super) async fn stranded_pass(deps: &LoopDeps) -> usize {
    let stuck =
        match oxy_airconductor::crud::find_stuck_runs(&deps.db, STRANDED_GRACE_SECS, None).await {
            Ok(stuck) => stuck,
            Err(e) => {
                tracing::warn!(target: "recovery", error = %e, "stranded pass: probe failed");
                return 0;
            }
        };
    let (drivable, _) = partition_drivable(stuck, deps.policy);
    let workspaces: HashSet<uuid::Uuid> = drivable.iter().map(|r| r.workspace_id).collect();
    let mut total = 0;
    for workspace_id in workspaces {
        total += drive_workspace(deps, workspace_id).await;
    }
    total
}

/// Drive one workspace's stranded runs, if a context can be built for it.
async fn drive_workspace(deps: &LoopDeps, workspace_id: uuid::Uuid) -> usize {
    let row = match entity::workspaces::Entity::find_by_id(workspace_id)
        .one(&deps.db)
        .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return 0,
        Err(e) => {
            tracing::warn!(target: "recovery", error = %e, %workspace_id, "stranded pass: workspace lookup failed");
            return 0;
        }
    };
    let Some(path) = row.path.as_deref() else {
        return 0;
    };
    let at = WorkspaceAt {
        id: workspace_id,
        path,
        revision: row.current_revision_id,
    };
    let Some(ctx) = deps.host.worker_context(&deps.db, &deps.preagg, at).await else {
        return 0;
    };
    deps.host
        .drive_stranded_runs(RecoverArgs {
            db: &deps.db,
            runtime: deps.runtime.clone(),
            ctx,
            router: deps.router.clone(),
            workspace_id: Some(workspace_id),
            preagg: &deps.preagg,
            policy: deps.policy,
        })
        .await
}
