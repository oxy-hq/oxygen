//! The global driver's composition: what its loops call at tier 3.
//!
//! The loops themselves (startup recovery for in-flight agentic runs, the
//! periodic global-driver loop, the latency worker, the shutdown hooks and the
//! in-process gate) are `oxy_commands::drivers::recovery` since domain
//! G-root-a (2026-12-01), out of this crate so an edit here no longer
//! recompiles them. They may not name `agentic-pipeline` or a surface, so this
//! module implements their `DriverHost` over both: the recovery entry points
//! and the schedule ticks, the run resolver (`super::run_resolver`), the
//! `TaskSpec::Custom` registry over the surfaces' seams
//! ([`build_custom_task_registry`]) and the periodic cloud tick
//! (`super::periodic`), and each workspace's context with the per-driver cache
//! it is kept in (the workspace runtime's `driver_ctx` builders and
//! `workspace_cache`, domain S3-4). Every recovery entry point the drivers reach is called
//! here, each handed `super::run_resolver` and the registry, so no driver can
//! reach one without them.
//!
//! The paths the commands and tests use (`crate::drivers::recovery::*`) are
//! kept: the moved API is re-exported, and [`spawn_recovery`] keeps its
//! signature, building the host from the [`CustomTasks`] it is handed.

use std::sync::Arc;

use agentic_http::AgenticState;
use agentic_pipeline::platform::PlatformContext;
use agentic_pipeline::recovery::{recover_active_runs, recover_stranded_runs};
use agentic_runtime::state::RuntimeState;
use oxy_commands::drivers::host::{
    DriverContext, DriverHost, PeriodicTick, RecoverArgs, WorkspaceAt,
};
use oxy_shared::serve_mode::ServeMode;

use oxy_app_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_workspace_runtime::driver_ctx::{
    DriverEnv, build_commit_compile_ctx, build_local_project_ctx,
};
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::workspace_cache::{WorkspaceContextCache, new_workspace_context_cache};
// `worker_ctx` is re-exported so `periodic` keeps this path.
pub(crate) use oxy_workspace_runtime::driver_ctx::worker_ctx;

/// The custom-app task kinds the composition root handed in, with the driver
/// ports, shared by every driver loop this process runs.
pub(super) use crate::agentic_surface::CustomTasks;

pub use oxy_commands::drivers::recovery::{
    StartupPass, await_shutdown_hooks, inproc_global_worker_enabled, inproc_global_worker_interval,
    register_shutdown_hook, spawn_shutdown_hook,
};
// `commands::worker_tests` reads the gate's name here.
#[cfg(test)]
pub use oxy_commands::drivers::recovery::INPROC_GLOBAL_WORKER_ENV;

/// Spawn startup recovery and, where this process runs the global driver, its
/// loops (`oxy_commands::drivers::recovery::spawn_recovery`, which documents
/// both). Returns immediately.
///
/// `custom_tasks` becomes the drivers' host ([`ServerDriverHost`]): every
/// registry a driver injects is built from it.
pub fn spawn_recovery(
    agentic_state: Arc<AgenticState>,
    mode: ServeMode,
    // The node's Layer-1 preagg cache, from the same `AppState` the HTTP
    // middleware reads (see the moved function).
    preagg: PreaggCacheCtx,
    custom_tasks: CustomTasks,
    startup: StartupPass,
) {
    oxy_commands::drivers::recovery::spawn_recovery(
        agentic_state,
        mode,
        preagg,
        Arc::new(ServerDriverHost {
            custom_tasks,
            ws_cache: new_workspace_context_cache(),
        }),
        startup,
    );
}

/// The drivers' [`DriverHost`]: each method is the call the loops made inline
/// before G-root-a, with the resolver and the registry built exactly as each
/// call site built them.
struct ServerDriverHost {
    custom_tasks: CustomTasks,
    /// The long-lived context cache every loop of this driver shares (§12
    /// FU4c), so repeated ticks reuse a workspace's context instead of
    /// rebuilding it. One per host, as it was one per `spawn_recovery` in the
    /// loops before domain S3-4: one host is built per call.
    ws_cache: Arc<WorkspaceContextCache>,
}

/// Both faces of one built context, as the loops hold it.
fn driver_context(ctx: Arc<OxyProjectContext>) -> DriverContext {
    DriverContext {
        platform: ctx.clone(),
        workspace: ctx,
    }
}

#[async_trait::async_trait]
impl DriverHost for ServerDriverHost {
    async fn local_context(
        &self,
        db: &sea_orm::DatabaseConnection,
        cwd: &std::path::Path,
        preagg: &PreaggCacheCtx,
    ) -> Option<DriverContext> {
        // The host ports are built on a miss only, as the loops built them.
        let ctx = self
            .ws_cache
            .get_or_build(oxy_shared::serve_mode::LOCAL_WORKSPACE_ID, || async {
                let host = crate::runtime_host::runtime_host();
                build_local_project_ctx(cwd, db, &preagg.parts(), &host).await
            })
            .await?;
        Some(driver_context(ctx))
    }

    async fn worker_context(
        &self,
        db: &sea_orm::DatabaseConnection,
        preagg: &PreaggCacheCtx,
        workspace: WorkspaceAt<'_>,
    ) -> Option<DriverContext> {
        let host = crate::runtime_host::runtime_host();
        let env = DriverEnv {
            db,
            preagg: &preagg.parts(),
            host: &host,
        };
        worker_ctx::worker_project_ctx(
            &self.ws_cache,
            workspace.id,
            workspace.path,
            workspace.revision,
            env,
        )
        .await
        .map(driver_context)
    }

    async fn commit_compile_context(
        &self,
        db: &sea_orm::DatabaseConnection,
        preagg: &PreaggCacheCtx,
        workspace_id: uuid::Uuid,
        path: &str,
    ) -> Option<DriverContext> {
        let host = crate::runtime_host::runtime_host();
        build_commit_compile_ctx(workspace_id, path, db, &preagg.parts(), &host)
            .await
            .map(driver_context)
    }

    fn announce_reconcile(&self) {
        oxy_compile_runtime::reconcile::announce();
    }

    fn preview_runs(&self) -> oxy_previews::queue::PreviewRuns {
        crate::runtime_host::preview_runs()
    }

    async fn resume_active_runs(&self, args: RecoverArgs<'_>) -> usize {
        let db = args.db;
        let platform: Arc<dyn PlatformContext> = args.ctx.platform;
        recover_active_runs(
            db.clone(),
            args.runtime,
            platform,
            super::run_resolver(db),
            args.router,
            args.workspace_id,
            build_custom_task_registry(db, args.preagg, &self.custom_tasks),
            args.policy,
        )
        .await
    }

    async fn drive_stranded_runs(&self, args: RecoverArgs<'_>) -> usize {
        let db = args.db;
        let platform: Arc<dyn PlatformContext> = args.ctx.platform;
        recover_stranded_runs(
            db.clone(),
            args.runtime,
            platform,
            super::run_resolver(db),
            args.router,
            args.workspace_id,
            build_custom_task_registry(db, args.preagg, &self.custom_tasks),
            args.policy,
        )
        .await
    }

    async fn drive_pending_runs(&self, args: RecoverArgs<'_>) -> usize {
        drive_pending(
            args.db,
            &args.runtime,
            args.ctx.platform,
            &args.router,
            args.workspace_id,
            args.preagg,
            &self.custom_tasks,
            args.policy,
        )
        .await
    }

    async fn tick_schedules(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
        ctx: &DriverContext,
    ) -> usize {
        // Airway seeds need a workspace surface: the context's other face.
        agentic_pipeline::scheduler::tick_schedules(db, workspace_id, ctx.workspace.as_ref()).await
    }

    async fn tick_monitor_schedules(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
        ctx: DriverContext,
    ) -> usize {
        agentic_pipeline::scheduler::tick_monitor_schedules(db, workspace_id, ctx.platform).await
    }

    async fn tick_health_schedules(&self, db: &sea_orm::DatabaseConnection) -> usize {
        agentic_pipeline::scheduler::tick_health_schedules(db).await
    }

    async fn tick_preagg_schedules(&self, db: &sea_orm::DatabaseConnection) -> usize {
        agentic_pipeline::scheduler::tick_preagg_schedules(db).await
    }

    async fn periodic_tick(&self, tick: PeriodicTick) -> usize {
        super::periodic::tick(&super::periodic::TickDeps {
            db: tick.db,
            runtime: tick.runtime,
            router: tick.router,
            ws_cache: self.ws_cache.clone(),
            preagg: tick.preagg,
            custom_tasks: self.custom_tasks.clone(),
            policy: tick.policy,
        })
        .await
    }

    async fn bootstrap_monitors_from_file(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
        cwd: &std::path::Path,
    ) {
        super::periodic::monitors::bootstrap_from_file(db, workspace_id, cwd).await;
    }

    async fn startup_housekeeping(&self, db: &sea_orm::DatabaseConnection, prune_orphans: bool) {
        super::periodic::reconcile::startup_housekeeping(db, prune_orphans).await;
    }
}

/// Build the host-side registry of `TaskSpec::Custom` executors injected into
/// the global-run driver: the kinds `oxy-app` runs itself, then the ones the
/// extracted surfaces hand in (`SurfaceSeams::tasks`). See `internal-docs/agentic-runtime-integration.md`
/// ("One-shot queue work: `TaskSpec::Custom` + `CustomTaskRegistry`").
pub(super) fn build_custom_task_registry(
    db: &sea_orm::DatabaseConnection,
    preagg: &PreaggCacheCtx,
    tasks: &CustomTasks,
) -> Arc<agentic_runtime::worker::CustomTaskRegistry> {
    use oxy_api_semantic::preagg_executor::PreaggTaskExecutor;
    let mut reg = agentic_runtime::worker::CustomTaskRegistry::new();
    // Insights delivery (`anomaly_notify`, queued after a monitor scan whose
    // `.monitor.yml` has a `notify:` block) is `oxy-api-metric-monitoring`'s
    // since 2026-11-21 and arrives through `tasks` below; a process whose seams
    // lack it refuses to start (`require_task_kinds`, `ANOMALY_TASK_KINDS`).
    // A custom app's procedure run (`custom_app_procedure_run`) is
    // `oxy-api-custom-apps`'; it runs on the automation driver port, so it is
    // registered with the ports below (`driver_tasks`, depth agentic-4 B4).
    // A chat run (`/analytics`) and a served chat's memory merge run as the
    // requester the run records, never as this driver; with the custom app's
    // ask, their sibling, they start agents through the driver ports, so they
    // are registered with them below (`driver_tasks`, depth agentic-4 B3).
    // Same shape as health eval: one executor instance, workspace context
    // rebuilt fresh per task from `workspace_id` in the payload. See
    // `preagg_executor`'s module doc for why this replaced a single
    // startup-bound worker.
    reg.register(
        super::driver_tasks::PREAGG_CYCLE_KIND,
        Arc::new(PreaggTaskExecutor {
            db: db.clone(),
            runtime: crate::surface_contexts::semantic::SemanticRuntimeAdapter::port(
                crate::runtime_host::runtime_host(),
            ),
        }),
    );
    // Workspace previews' kinds (the change check, the TTL drop, the
    // transform compare) are `oxy-api-previews`' since 2026-11-14, handed in
    // with the surfaces' kinds below (`PREVIEW_TASK_KINDS`); its Airway sample
    // runs on the airway driver port, so `driver_tasks` registers it (B4).
    // The surfaces' kinds, handed in by the composition root
    // (`SurfaceSeams::tasks`): the custom-app kinds, the experiment and
    // simulation kinds (`oxy-api-experiment`: a simulation run, the price job,
    // read-back, the estimate, the interim reading), and the notification kinds
    // (`oxy-api-notifications`: a send's push, email and Slack delivery —
    // `ctx.notify`'s and every platform notice's, queued in the send's own
    // transaction — and the summary of the pushes quiet hours held), and
    // insights delivery (`oxy-api-metric-monitoring`). A kind absent here
    // fails its tasks as unknown, so `require_task_kinds` refuses to start a
    // process without the custom-app, notification, anomaly and preview ones,
    // and
    // `oxy-server`'s own test holds the experiment ones to the composition.
    let (compile_host, compile_dispatcher, monitoring) = (
        crate::runtime_host::compile_host(),
        crate::runtime_host::compile_dispatcher(),
        crate::runtime_host::monitoring(),
    );
    let compiled_revisions = oxy_app_core::app_state::compiled_revisions();
    let workspace_opener: std::sync::Arc<dyn oxy_workspace_runtime::runtime_host::WorkspaceOpener> =
        crate::workspace_ports::workspace_opener();
    let decision_ports = crate::runtime_host::decision_ports();
    let run_queue = crate::runtime_host::run_queue();
    let deps = oxy_app_core::seams::TaskDeps {
        db,
        preagg,
        compile_host: &compile_host,
        compile_dispatcher: &compile_dispatcher,
        monitoring: &monitoring,
        compiled_revisions: &compiled_revisions,
        decision_host: tasks.decision_host.as_ref(),
        decision_ports: &decision_ports,
        workspace_opener: &workspace_opener,
        local_duckdb: crate::workspace_ports::local_duckdb(),
        feature_flags: crate::workspace_ports::feature_flags(),
        metric_usage: crate::workspace_ports::metric_usage(),
        run_queue: &run_queue,
    };
    // A decision run's module runs on the isolate the composition root's host opens.
    // No host, no kind: a queued run fails as unknown here and is retried where there
    // is one.
    let seams = tasks.seams.iter().filter(|seam| {
        seam.kind != oxy_app_core::seams::DECISION_RUN_TASK_KIND || deps.decision_host.is_some()
    });
    for seam in seams {
        reg.register(seam.kind, (seam.build)(&deps));
    }
    // The kinds whose executors need the driver ports (the health eval, the
    // eval run, the chat run, the memory merge, the custom-app ask, the
    // procedure run, the preview sample) are this root's to build:
    // `driver_tasks`. A seam that also hands in one of those kinds, or the
    // preagg cycle's, is refused at startup (`driver_tasks::require_task_kinds`),
    // so `CustomTaskRegistry::register`'s duplicate panic is only a backstop.
    super::driver_tasks::register(&mut reg, &deps, &tasks.drivers);
    #[cfg(test)]
    tasks.apply_test_replacements(&mut reg);
    Arc::new(reg)
}

/// `recover_pending_global_runs` with the matching workspace filter.
#[allow(clippy::too_many_arguments)]
async fn drive_pending(
    db: &sea_orm::DatabaseConnection,
    runtime: &Arc<RuntimeState>,
    platform: Arc<dyn PlatformContext>,
    router: &Arc<dyn agentic_runtime::router::TaskRouter>,
    workspace_id: Option<uuid::Uuid>,
    preagg: &PreaggCacheCtx,
    custom_tasks: &CustomTasks,
    policy: agentic_pipeline::recovery::DrivePolicy,
) -> usize {
    // The latency worker is where freshly-seeded Global runs (incl. per-workspace
    // `health_eval_workspace` Custom tasks) are drained, so inject the host's
    // Custom-kind executors here. Cheap to build per call (a few Arc clones).
    let custom_executors = build_custom_task_registry(db, preagg, custom_tasks);
    // The real gate: `policy` is checked inside `recover_pending_global_runs`,
    // immediately before `try_acquire_driver`, so a declined run keeps
    // `driver_id IS NULL` and stays selectable by a node that can take it. It
    // is the caller's value, not a fresh read — see `drive_policy::drive_policy_for`
    // for what is declined where, and why.
    agentic_pipeline::recovery::recover_pending_global_runs(
        db.clone(),
        runtime.clone(),
        platform,
        // Preview-owned roots get the preview platform, a custom-app ask its
        // caller's context; everything else `platform`.
        super::run_resolver(db),
        router.clone(),
        workspace_id,
        custom_executors,
        policy,
    )
    .await
}

#[cfg(test)]
mod agent_ask_tests;

#[cfg(test)]
mod procedure_run_tests;

#[cfg(test)]
mod seam_tests;
