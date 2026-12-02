//! What the global driver needs from the composition root, as one required
//! port (domain G-root-a, 2026-12-01).
//!
//! The loops in [`super::recovery`] decide *when* and *for which workspace*;
//! what they then call is `agentic-pipeline`'s (the recovery entry points and
//! the schedule ticks, tier 3), or `oxy-server`'s own (the task registry over
//! the surfaces' seams, the run resolver over two surfaces, the claimed
//! periodic cloud tick, the monitor bootstrap and the startup housekeeping).
//! This crate may name neither, so `oxy-server` implements [`DriverHost`] over
//! them and hands it to [`super::recovery::spawn_recovery`]. It is required,
//! never an `Option`: a driver that is not handed it does not compile.
//!
//! Each method is one call the loops made inline before the move, with the
//! same arguments, in the same order. The resolver and the task registry are
//! not passed per call: [`DriverHost::resume_active_runs`],
//! [`DriverHost::drive_stranded_runs`] and [`DriverHost::drive_pending_runs`]
//! build them, as every call site did, so a recovery entry point cannot be
//! reached without them.

use std::path::Path;
use std::sync::Arc;

use agentic_runtime::drive_policy::DrivePolicy;
use agentic_runtime::router::TaskRouter;
use agentic_runtime::state::RuntimeState;
use oxy_app_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use oxy_workspace_runtime::workspace_cache::WorkspaceContextCache;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// One recovery pass over one workspace's runs (or every workspace's, with
/// `workspace_id: None`), on `ctx`.
pub struct RecoverArgs<'a> {
    pub db: &'a DatabaseConnection,
    pub runtime: Arc<RuntimeState>,
    /// The workspace's context: the run platform, and what the task registry's
    /// executors rebuild from.
    pub ctx: Arc<OxyProjectContext>,
    pub router: Arc<dyn TaskRouter>,
    pub workspace_id: Option<Uuid>,
    pub preagg: &'a PreaggCacheCtx,
    /// This process's one drive policy (`super::drive_policy::drive_policy`).
    pub policy: DrivePolicy,
}

/// The claimed periodic cloud tick's inputs (`oxy-server`'s
/// `drivers::periodic::tick`), minus the task kinds the host holds.
pub struct PeriodicTick {
    pub db: DatabaseConnection,
    pub runtime: Arc<RuntimeState>,
    pub router: Arc<dyn TaskRouter>,
    pub ws_cache: Arc<WorkspaceContextCache>,
    pub preagg: PreaggCacheCtx,
    pub policy: DrivePolicy,
}

/// The composition root's half of the global driver. See the module docs.
#[async_trait::async_trait]
pub trait DriverHost: Send + Sync {
    /// The workspace runtime's host ports, built fresh per call as before
    /// (`oxy-server`'s `runtime_host::runtime_host`).
    fn runtime_host(&self) -> RuntimeHost;

    /// Say at boot how the compile reconcile is configured
    /// (`oxy_compile_runtime::reconcile::announce`, tier 3 since domain S6).
    fn announce_reconcile(&self);

    /// The preview queue's run ports (domain R7) the per-pass preview step
    /// writes runs through (`oxy-server`'s `runtime_host::preview_runs`).
    fn preview_runs(&self) -> oxy_previews::queue::PreviewRuns;

    /// The one-shot startup pass: resume every interrupted run
    /// (`agentic_pipeline::recovery::recover_active_runs`).
    async fn resume_active_runs(&self, args: RecoverArgs<'_>) -> usize;

    /// The periodic pass: drive stranded runs only
    /// (`agentic_pipeline::recovery::recover_stranded_runs`).
    async fn drive_stranded_runs(&self, args: RecoverArgs<'_>) -> usize;

    /// The latency worker's pass: drive freshly queued Global runs
    /// (`oxy-server`'s `drivers::recovery::drive_pending`, over
    /// `agentic_pipeline::recovery::recover_pending_global_runs`).
    async fn drive_pending_runs(&self, args: RecoverArgs<'_>) -> usize;

    /// Fire the workspace's due cron schedules
    /// (`agentic_pipeline::scheduler::tick_schedules`).
    async fn tick_schedules(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        ctx: &Arc<OxyProjectContext>,
    ) -> usize;

    /// Enqueue the workspace's due monitor scans
    /// (`agentic_pipeline::scheduler::tick_monitor_schedules`).
    async fn tick_monitor_schedules(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        ctx: Arc<OxyProjectContext>,
    ) -> usize;

    /// Fire the due workspace-health rows
    /// (`agentic_pipeline::scheduler::tick_health_schedules`).
    async fn tick_health_schedules(&self, db: &DatabaseConnection) -> usize;

    /// Fire the due pre-aggregation cycles
    /// (`agentic_pipeline::scheduler::tick_preagg_schedules`).
    async fn tick_preagg_schedules(&self, db: &DatabaseConnection) -> usize;

    /// The cloud periodic tick: claim a bounded batch of workspaces and drive
    /// each (`oxy-server`'s `drivers::periodic::tick`).
    async fn periodic_tick(&self, tick: PeriodicTick) -> usize;

    /// Local mode: bootstrap the monitor schedules from the working copy's
    /// `.monitor.yml` files (`drivers::periodic::monitors::bootstrap_from_file`).
    async fn bootstrap_monitors_from_file(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        cwd: &Path,
    );

    /// Legacy-row and orphan cleanup, once per boot
    /// (`drivers::periodic::reconcile::startup_housekeeping`).
    async fn startup_housekeeping(&self, db: &DatabaseConnection, prune_orphans: bool);
}
