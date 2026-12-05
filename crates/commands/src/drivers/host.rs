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
//!
//! Since domain S3-4 the host also builds each workspace's context
//! ([`DriverHost::local_context`], [`DriverHost::worker_context`],
//! [`DriverHost::commit_compile_context`]) and owns the per-driver context
//! cache those builds go through, so this crate never names the workspace
//! runtime. The loops hold the context as a [`DriverContext`] and only hand it
//! back.

use std::path::Path;
use std::sync::Arc;

use agentic_core::task_router::TaskRouter;
use agentic_runtime::drive_policy::DrivePolicy;
use agentic_runtime::platform::PlatformContext;
use agentic_runtime::state::RuntimeState;
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// One workspace's context as the host built it: the run platform, and the
/// workspace surface a scheduled automation reads, both faces of the one
/// build (so of one revision). The loops never look into it.
#[derive(Clone)]
pub struct DriverContext {
    pub platform: Arc<dyn PlatformContext>,
    pub workspace: Arc<dyn agentic_automation::WorkspaceContext>,
}

/// A cloud workspace a driver builds a context for: its id, its working-copy
/// path, and the revision it is pinned to (`None`: the default branch's).
#[derive(Clone, Copy)]
pub struct WorkspaceAt<'a> {
    pub id: Uuid,
    pub path: &'a str,
    pub revision: Option<Uuid>,
}

/// One recovery pass over one workspace's runs (or every workspace's, with
/// `workspace_id: None`), on `ctx`.
pub struct RecoverArgs<'a> {
    pub db: &'a DatabaseConnection,
    pub runtime: Arc<RuntimeState>,
    /// The workspace's context: the run platform, and what the task registry's
    /// executors rebuild from.
    pub ctx: DriverContext,
    pub router: Arc<dyn TaskRouter>,
    pub workspace_id: Option<Uuid>,
    pub preagg: &'a PreaggCacheCtx,
    /// This process's one drive policy (`super::drive_policy::drive_policy`).
    pub policy: DrivePolicy,
}

/// The claimed periodic cloud tick's inputs (`oxy-server`'s
/// `drivers::periodic::tick`), minus the task kinds and the context cache the
/// host holds.
pub struct PeriodicTick {
    pub db: DatabaseConnection,
    pub runtime: Arc<RuntimeState>,
    pub router: Arc<dyn TaskRouter>,
    pub preagg: PreaggCacheCtx,
    pub policy: DrivePolicy,
}

/// The composition root's half of the global driver. See the module docs.
#[async_trait::async_trait]
pub trait DriverHost: Send + Sync {
    /// Local mode's one workspace context, over the working copy at `cwd`:
    /// from the host's context cache, built on a miss
    /// (`driver_ctx::build_local_project_ctx`). `None` when it cannot be built.
    async fn local_context(
        &self,
        db: &DatabaseConnection,
        cwd: &Path,
        preagg: &PreaggCacheCtx,
    ) -> Option<DriverContext>;

    /// A cloud workspace's context at its pinned revision, from the host's
    /// context cache (`driver_ctx::worker_ctx::worker_project_ctx`). `None`
    /// when nothing is compiled and this node cannot compile a working copy.
    async fn worker_context(
        &self,
        db: &DatabaseConnection,
        preagg: &PreaggCacheCtx,
        workspace: WorkspaceAt<'_>,
    ) -> Option<DriverContext>;

    /// The context a commit compile runs under, for a workspace with nothing
    /// compiled yet (`driver_ctx::build_commit_compile_ctx`); never cached.
    async fn commit_compile_context(
        &self,
        db: &DatabaseConnection,
        preagg: &PreaggCacheCtx,
        workspace_id: Uuid,
        path: &str,
    ) -> Option<DriverContext>;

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
        ctx: &DriverContext,
    ) -> usize;

    /// Enqueue the workspace's due monitor scans
    /// (`agentic_pipeline::scheduler::tick_monitor_schedules`).
    async fn tick_monitor_schedules(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        ctx: DriverContext,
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
