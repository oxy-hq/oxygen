//! `oxy worker` — run an agentic worker process standalone.
//!
//! The body, its helpers and the health listener are `oxy-commands`'
//! (`oxy_commands::worker`) since domain G-root-a part 2 (audit B7); see that
//! module for what the process does and the deployment guidance. This module
//! keeps the CLI (`WorkerArgs`, whose doc comments are the `--help` text), the
//! seams the composition hands the worker (`WorkerSeams`), and
//! [`WorkerComposition`]: the `oxy_commands::worker::WorkerHost` the body
//! calls, over what only this binary can name (the deployment config, the role
//! manifest, the migrator, the runtime host, the run drivers' composition, the
//! fleet jobs and the worker metrics).

use std::sync::Arc;

use agentic_core::task_router::TaskRouter;
use async_trait::async_trait;
use axum::Router;
use clap::Parser;
use oxy_commands::boot::BootHost;
use oxy_commands::worker::{RuntimeHandles, WorkerHost, WorkerOptions};
use oxy_shared::errors::OxyError;
use sea_orm::DatabaseConnection;
use tokio_util::sync::CancellationToken;

use crate::drivers::recovery::{StartupPass, spawn_recovery as spawn_run_drivers};
use crate::worker_runtime::WorkerRuntime;
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;

/// Arguments for the `oxy worker` command.
#[derive(Parser, Debug, Clone)]
pub struct WorkerArgs {
    /// Enable enterprise features when running migrations.
    ///
    /// Matches the same `--enterprise` flag on `oxy serve`; tracked separately
    /// so migration code can branch without re-reading the serve args.
    #[clap(long, default_value_t = false)]
    pub enterprise: bool,

    /// Skip running migrations at startup.
    ///
    /// Useful when scaling a fleet behind a leader that already ran them, or
    /// when migrations are run as a separate `oxy migrate` job in CI/CD.
    /// Default OFF — the first standalone worker on a fresh deployment still
    /// runs migrations exactly like `oxy serve` does.
    #[clap(long, default_value_t = false)]
    pub skip_migrations: bool,

    /// Override the reaper pre-pass interval in seconds.
    ///
    /// Falls back to `OXY_WORKER_RECOVERY_INTERVAL_SECS`, then to 30s. At the
    /// default it is a no-op: the pass only fires below the background
    /// reaper's own cadence, so this is an incident-triage knob
    /// (`--recovery-interval-secs 5`), not the one that paces run driving.
    ///
    /// **Run driving is paced separately**, by
    /// `OXY_INPROC_GLOBAL_WORKER_INTERVAL_SECS` (periodic stranded-run tick,
    /// default 30s) and `OXY_LATENCY_WORKER_INTERVAL_MS` (freshly-seeded
    /// Global runs, default 1s) — the same two knobs that pace the loops
    /// inside `oxy serve`, because it is the same code.
    #[clap(long)]
    pub recovery_interval_secs: Option<u64>,

    /// Bind a tiny server on this TCP port exposing `/healthz`, `/readyz` and
    /// `/metrics`. No Oxy application routes are mounted here.
    ///
    /// Leaving it unset costs more than the k8s probes: `/metrics` is where an
    /// HPA reads outstanding work (`oxy_queue_depth_queued` +
    /// `oxy_queue_depth_claimed`) against `oxy_worker_capacity` to size the
    /// fleet, so an unset port removes the scrape target too.
    ///
    /// Aggregation differs per metric — DB-sourced, process-local and
    /// per-replica gauges each take a different function, and the two halves of
    /// the HPA query are not the same one. Getting it wrong silently mis-sizes
    /// the fleet or silences an alert. The module header of
    /// `server/worker_metrics.rs` is the authority; read it before writing a
    /// query.
    ///
    /// Falls back to `OXY_WORKER_HEALTH_PORT`. Default OFF (no port bound).
    #[clap(long)]
    pub health_port: Option<u16>,
}

/// The parts of `SurfaceSeams` a worker takes: it mounts no routes, so it is
/// not handed the rest.
pub struct WorkerSeams {
    /// The custom-app task kinds this worker can run (`SurfaceSeams::tasks`).
    pub tasks: Vec<crate::router::TaskSeam>,
    /// The surfaces' singleton ticks (`SurfaceSeams::global_ticks`); this
    /// process runs the global driver when its role says so, and the driver
    /// reads them.
    pub global_ticks: Vec<crate::router::GlobalTickSeam>,
    /// The jobs whose answer is global rather than per replica
    /// (`SurfaceSeams::fleet_jobs`): on a split fleet the workers are the only
    /// processes that run singleton work, so they start them, and each job
    /// claims its interval so the fleet runs it once.
    pub fleet_jobs: Vec<crate::router::FleetJobSeam>,
    /// The notifications surface's boot hooks (`SurfaceSeams::notifications`):
    /// a worker both raises and delivers notifications, so it refuses to start
    /// without them.
    pub notifications: Option<crate::router::NotificationsSeam>,
    /// `ctx.math`'s starts and reads (`SurfaceSeams::decision_runs`), installed
    /// process-wide for the functions this worker runs.
    pub decision_runs: Option<std::sync::Arc<dyn oxy_surface_core::function_seam::DecisionRuns>>,
}

impl WorkerSeams {
    /// Before anything is built: refuse a worker missing what its fleet relies on, and
    /// install what the process reads globally.
    fn require_and_install(&mut self) -> Result<(), OxyError> {
        // A worker without an executor for a kind `oxy-app` queues would claim those
        // tasks and fail them as unknown.
        crate::router::require_task_kinds(&self.tasks).map_err(OxyError::RuntimeError)?;
        crate::router::install_global_ticks(&self.global_ticks);
        // `ctx.math`'s starts and reads, for the functions this worker runs.
        oxy_surface_core::seams::install_decision_runs(self.decision_runs.take());
        crate::router::require_notifications(self.notifications.as_ref())
            .map_err(OxyError::RuntimeError)?;
        // Nothing else on a split fleet runs these, so a worker without them is a
        // composition error, not a smaller worker.
        crate::router::require_fleet_jobs(&self.fleet_jobs).map_err(OxyError::RuntimeError)
    }
}

/// Entry point for `oxy worker`: the body is `oxy_commands::worker::run_worker`,
/// over [`WorkerComposition`].
pub async fn run_worker(args: WorkerArgs, seams: WorkerSeams) -> Result<(), OxyError> {
    let options = WorkerOptions {
        enterprise: args.enterprise,
        skip_migrations: args.skip_migrations,
        recovery_interval_secs: args.recovery_interval_secs,
        health_port: args.health_port,
        // This binary's identity: `GITHUB_SHA` is read at build time, and only
        // this crate's build script reruns when it changes.
        version: env!("CARGO_PKG_VERSION"),
        commit: option_env!("GITHUB_SHA").unwrap_or("unknown"),
    };
    oxy_commands::worker::run_worker(options, Box::new(WorkerComposition { seams })).await
}

/// The `oxy_commands::worker::WorkerHost` this binary hands the worker body:
/// the seams the composition built.
pub struct WorkerComposition {
    seams: WorkerSeams,
}

#[async_trait(?Send)]
impl BootHost for WorkerComposition {
    fn init_config_and_role(&mut self) -> Result<crate::role_manifest::Role, OxyError> {
        // Same first line as `start_server_and_web_app`, and for a sharper reason
        // here. `current_process_role()` falls back to `Role::All` when nothing set
        // the `OnceLock`, so a standalone `oxy worker` declared itself the node that
        // owns the workspace files:
        //
        //   - `OxyProjectContext::context_root` branches on `Serve | Worker` and
        //     took the filesystem arm instead, globbing an absent working copy —
        //     the "no databases configured" failure its own comment names.
        //   - `process_owns_workspace_files()` was true, so the workspace
        //     middleware published the `WorkingCopy` extension on a pod with none.
        //   - `process_is_fs_writable()` was true, so a missing root read as
        //     "materializing" (503) rather than as the normal state of a worker.
        //
        // Only a deployment that already sets `OXY_ROLE=worker` changes behaviour —
        // which is the deployment that was being mis-described.
        // Defaults to `Worker`, not `All`: running this command IS the declaration,
        // and `All` is the value that claims the workspace filesystem. A chart that
        // never sets `OXY_ROLE` would otherwise get all three wrong branches below
        // anyway. An explicit `OXY_ROLE` still wins.
        crate::boot_config::init()
            .map_err(|e| OxyError::ConfigurationError(format!("worker: {e}")))?;
        let role = crate::role_manifest::init_process_role_from_env_with_default(
            crate::role_manifest::Role::Worker,
        );
        // NOTE: do not add a second `init_process_role_from_env()` here. This PR
        // originally did, before main's #2822 added the `_with_default(Worker)`
        // call above, and the merge kept both. The second one is not an idempotent
        // no-op: `PROCESS_ROLE` is a `OnceLock` so the role stays `Worker`, but
        // `set_process_owns_workspace_files` is an `AtomicBool::store`, and with
        // `OXY_ROLE` unset the bare call recomputes `Role::All` and stores `true`
        // over the `false` the first call just wrote. The process then answers
        // `process_can_compile() == false` (reads the OnceLock) and
        // `process_owns_workspace_files() == true` (reads the atomic) — the exact
        // split-brain #2822 exists to remove, and worse than either end alone
        // because the two disagree. It also logs two contradictory
        // "role manifest initialised" lines.
        Ok(role)
    }

    fn check_process_env(&self, role: crate::role_manifest::Role) -> Result<(), OxyError> {
        // A worker is never the single process unless OXY_ROLE=all says so; its
        // secrets and custom-app files must come from state every node can read.
        crate::shared_state_check::check_process_env(role).map_err(OxyError::RuntimeError)?;
        // And it is never the guest-mode single process either: refuse without a
        // sign-in provider, as `serve` does for its fleet roles.
        crate::auth_provider_check::check(role, crate::auth_provider_check::provider_configured())
            .map_err(OxyError::RuntimeError)
    }

    fn install_notifications(&mut self) -> Result<bool, OxyError> {
        // `require_and_install` already refused a worker without the hooks.
        Ok(matches!(
            self.seams.notifications,
            Some(hooks) if !(hooks.install)(
                crate::runtime_host::run_queue(),
                crate::slack_ports::slack_direct_messages(),
                crate::custom_apps_contract_ports::live_builds(),
            )
        ))
    }

    async fn load_master_key(&self) -> Result<(), OxyError> {
        crate::shared_state_check::load_master_key()
            .await
            .map_err(OxyError::RuntimeError)
    }

    fn skip_migrations_requested(&self) -> bool {
        crate::cli::commands::migrate::skip_migrations_requested()
    }

    async fn run_migrations(&self, enterprise: bool) -> Result<(), OxyError> {
        crate::cli::commands::migrate::run_database_migrations(enterprise).await
    }

    async fn check_encryption_key(&self) -> Result<(), OxyError> {
        crate::shared_state_check::check_encryption_key()
            .await
            .map_err(OxyError::RuntimeError)
    }

    async fn after_migrations(&self) {
        if let Some(hooks) = self.seams.notifications {
            (hooks.after_migrations)().await;
        }
    }

    async fn install_airway_deployment_tier(&self) {
        oxy_api_airway::boot::install_deployment_tier_from_env().await;
    }

    async fn finalize_observability(&self) {
        crate::observability_boot::finalize().await;
    }
}

impl RuntimeHandles for WorkerRuntime {
    fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    fn router(&self) -> &Arc<dyn TaskRouter> {
        &self.router
    }
}

#[async_trait(?Send)]
impl WorkerHost for WorkerComposition {
    fn require_and_install(&mut self) -> Result<(), OxyError> {
        self.seams.require_and_install()
    }

    async fn start_runtime(
        &self,
        shutdown: CancellationToken,
        worker_id: String,
    ) -> Result<Box<dyn RuntimeHandles>, OxyError> {
        Ok(Box::new(WorkerRuntime::start(shutdown, worker_id).await?))
    }

    fn dead_letter_ports(&self) -> fn() -> oxy_airconductor::crud::DeadLetterPorts {
        crate::runtime_host::dead_letter_ports
    }

    fn spawn_run_drivers(&mut self, runtime: &dyn RuntimeHandles, shutdown: &CancellationToken) {
        spawn_worker_run_drivers(runtime, shutdown, std::mem::take(&mut self.seams.tasks));
    }

    fn start_fleet_jobs(&self, runtime: &dyn RuntimeHandles, shutdown: &CancellationToken) {
        crate::drivers::fleet_jobs::start_fleet_jobs(
            &self.seams.fleet_jobs,
            &crate::router::FleetJobDeps {
                db: runtime.db(),
                shutdown,
            },
            crate::drivers::recovery::inproc_global_worker_enabled(),
        );
    }

    async fn metrics_router(
        &self,
        worker_id: &str,
        version: &'static str,
    ) -> Result<Router, OxyError> {
        let metrics_state = crate::worker_metrics::MetricsState {
            worker_id: std::sync::Arc::new(worker_id.to_string()),
            version,
            db: std::sync::Arc::new(oxy_platform::db::establish_connection().await.map_err(
                |e| OxyError::RuntimeError(format!("worker metrics: DB connect failed: {e}")),
            )?),
            capacity: crate::worker_metrics::ConcurrencyCaps::from_env(),
        };
        Ok(Router::new()
            .route(
                "/metrics",
                axum::routing::get(crate::worker_metrics::metrics),
            )
            .with_state(metrics_state))
    }
}

/// The run drivers this worker hosts, with the driver ports built over the same
/// `AgenticState` the loops run on (`crate::agentic_surface`). Out of
/// `oxy_commands::worker::run_worker` so the drivers are built beside the loops they go with.
fn spawn_worker_run_drivers(
    runtime: &dyn RuntimeHandles,
    shutdown: &CancellationToken,
    custom_tasks: Vec<crate::router::TaskSeam>,
) {
    let agentic_state =
        WorkerRuntime::agentic_state(runtime.db(), runtime.router(), shutdown.clone());
    spawn_run_drivers(
        agentic_state.clone(),
        // No Layer-1 preagg cache on this pod. `#3013` threaded the serve
        // node's cache into background work so queued runs resolve rollups on
        // the same tier their request-driven twins do; a standalone worker
        // builds no `AppState`, so it has none to pass.
        //
        // Correct but NOT free, and worth naming rather than discovering: a
        // run driven here compiles to warehouse SQL where the same run on an
        // `oxy serve` node would have hit a pre-aggregation. That is a
        // performance difference on exactly the work this change relocates.
        // Giving the worker its own cache is a follow-up, not a blocker.
        //
        // Not "identical either way", which is what this said first and is
        // stronger than the code supports: `RollupFreshness::ServeStale` is the
        // default posture, so a preagg-backed run on `oxy serve` can legitimately
        // answer from a rollup that is BEHIND the warehouse. The worker's
        // uncached answer is the fresher one. Same query, same semantics,
        // possibly different staleness — which is fine, and worth stating
        // accurately because "identical" is what someone will quote later.
        PreaggCacheCtx {
            cache: None,
            renewal_threshold_secs: None,
        },
        // The seams with the driver ports, over the state the drivers run on.
        crate::agentic_surface::CustomTasks::new(
            std::sync::Arc::from(custom_tasks),
            &agentic_state,
        )
        .with_production_decision_host(),
        StartupPass::Skip,
    );
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
