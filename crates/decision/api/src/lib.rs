//! The decision engine's HTTP surface: running a `.decision.yml` on the durable queue,
//! and the routes and `ctx.math` calls that start, poll, cancel and drill into a run.
//!
//! One bounded context, one crate (`internal-docs/domain-boundaries.md` S1, S8).
//! `oxy-decision` owns the language, the compiler and the engine and stays pure;
//! [`decision`] is the host half — the definition from the compile boundary, the inputs it
//! reads, the module on its isolate (through `oxy_surface_core::decision_seam`), what a run
//! stores and the reach a reader is held to; [`api`] is the thin handlers over it.
//!
//! Three seams into the `oxy-server` composition root:
//!
//! * [`public_routes`] + [`public_route_roles`] — `SurfaceSeams::public`: the
//!   `/projects/{project_id}/decisions/…` routes authenticate inline through the custom-app
//!   gate (a bundle's cookie or API key), so they sit beside the public tree, outside the
//!   auth stack, as they did in `oxy-app`'s `build_public_routes`. Every one is FleetOk: an
//!   enqueue, or a Postgres / Airhouse read.
//! * [`tasks`] — `SurfaceSeams::tasks`: the `decision_run` kind. Its module runs on the
//!   isolate the composition root's `decision_host` opens; a node without one registers no
//!   executor for it (`oxy-app`'s registry skips the kind).
//! * [`decision_runs`] — `SurfaceSeams::decision_runs`: what `ctx.math` starts and reads
//!   runs through, installed process-wide by `oxy-server`.
//!
//! Reads a workspace's semantic model and asks the custom-app domain who may open or publish
//! an app through the two ports in `oxy_surface_core::decision_ports`, which `oxy-server`
//! implements and hands to [`public_routes`], [`routes`], [`tasks`] (through `TaskDeps`),
//! [`decision_runs`] and [`run_isolated_child`]. Nothing below `oxy-server` depends on it.

// The handler futures sit under the public tree's middleware like every other surface
// crate's; raised before rustc's default query depth overflows at opt-level 3.
#![recursion_limit = "256"]

pub mod api;
pub mod decision;

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::TaskAssignment;
use agentic_core::task_executor::TaskExecutor;
use axum::Router;
use axum::routing::{get, post, put};
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};
use oxy_surface_core::decision_ports::DecisionPorts;
use oxy_surface_core::function_seam::{
    DecisionDetailQuery, DecisionLatestRun, DecisionLiveTarget, DecisionRunError, DecisionRunStart,
    DecisionRuns,
};
use oxy_surface_core::seams::{GlobalTickSeam, TaskSeam, TickPass};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use api::{
    decision_backtest_series, decision_builds, decision_comparison, decision_live, decision_run,
};
use decision::detail_airhouse::AirhouseDetailSink;
use decision::entities::SemanticEntityLister;
use decision::{DECISION_RUN_KIND, DecisionRunExecutor};

/// The decision routes, relative to `/api`, beside the public tree. Moved out of
/// `oxy-app`'s `build_public_routes` with their paths unchanged. POST queues a
/// `decision_run` task at the promoted revision; GET polls the run row and its candidates;
/// cancel closes the row and flags the task; detail reads the workspace's Airhouse; the list
/// (the IDE's Decisions page) reads the runs the caller may see. The caller must be able to
/// open an app whose build lists the decision, or publish decisions in the org. A
/// decision's builds are on the authenticated tree instead ([`routes`]).
pub fn public_routes(ports: &DecisionPorts) -> Router {
    Router::new()
        .route(
            "/projects/{project_id}/decisions/{name}/runs",
            post(decision_run::start_decision_run),
        )
        .route(
            "/projects/{project_id}/decisions/runs",
            get(decision_run::list_decision_runs),
        )
        .route(
            "/projects/{project_id}/decisions/runs/{run_id}",
            get(decision_run::poll_decision_run),
        )
        .route(
            "/projects/{project_id}/decisions/runs/{run_id}/cancel",
            post(decision_run::cancel_decision_run),
        )
        .route(
            "/projects/{project_id}/decisions/runs/{run_id}/detail",
            get(decision_run::read_decision_detail),
        )
        .route(
            "/projects/{project_id}/decisions/runs/{run_id}/search",
            get(decision_run::trace_decision_search),
        )
        .route(
            "/projects/{project_id}/decisions/{name}/comparisons",
            post(decision_comparison::start_decision_comparison),
        )
        .route(
            "/projects/{project_id}/decisions/comparisons/{comparison_id}",
            get(decision_comparison::read_decision_comparison),
        )
        .route(
            "/projects/{project_id}/decisions/{name}/backtests",
            post(decision_backtest_series::start_decision_backtest_series),
        )
        .route(
            "/projects/{project_id}/decisions/backtests/{series_id}",
            get(decision_backtest_series::read_decision_backtest_series),
        )
        .route(
            "/projects/{project_id}/decisions/{name}/live-parameters",
            put(decision_live::put_decision_live_parameters),
        )
        // The ports every handler reads through, required by this function's signature.
        .layer(axum::Extension(ports.clone()))
}

/// The decision builds (`oxyc decision publish` / `promote`, and their list), on the
/// authenticated API tree behind the server's auth stack, never the custom-app data plane
/// (review F11): publish and promote change the code production runs.
pub fn routes(ports: &DecisionPorts) -> Router {
    Router::new()
        .route(
            "/projects/{project_id}/decisions/{name}/builds",
            post(decision_builds::publish_decision_build)
                .get(decision_builds::list_decision_builds),
        )
        .route(
            "/projects/{project_id}/decisions/{name}/promote",
            post(decision_builds::promote_decision_build),
        )
        .layer(axum::Extension(ports.clone()))
}

/// Every route [`routes`] mounts, declared FleetOk: a build is written to the shared build
/// store and its pointers are Postgres rows, so any replica serves them.
pub fn route_roles() -> &'static [RouteRoleDecl] {
    &[
        RouteRoleDecl {
            method: "POST",
            path: "/projects/{project_id}/decisions/{name}/builds",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/projects/{project_id}/decisions/{name}/builds",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/projects/{project_id}/decisions/{name}/promote",
            role: FLEET,
        },
    ]
}

const FLEET: RouteRole = RouteRole::FleetOk;

/// Every route [`public_routes`] mounts, DECLARED FleetOk rather than left to the default:
/// start queues a task and the others read or close Postgres rows (detail reads the
/// workspace's Airhouse), so any replica
/// serves them and a run outlives the ide.
pub fn public_route_roles() -> &'static [RouteRoleDecl] {
    &[
        RouteRoleDecl {
            method: "POST",
            path: "/projects/{project_id}/decisions/{name}/runs",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/projects/{project_id}/decisions/runs",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/projects/{project_id}/decisions/runs/{run_id}",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/projects/{project_id}/decisions/runs/{run_id}/cancel",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/projects/{project_id}/decisions/runs/{run_id}/detail",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/projects/{project_id}/decisions/runs/{run_id}/search",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/projects/{project_id}/decisions/{name}/comparisons",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/projects/{project_id}/decisions/comparisons/{comparison_id}",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/projects/{project_id}/decisions/{name}/backtests",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/projects/{project_id}/decisions/backtests/{series_id}",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "PUT",
            path: "/projects/{project_id}/decisions/{name}/live-parameters",
            role: FLEET,
        },
    ]
}

/// The singleton work the global driver runs for this context each pass, for
/// `SurfaceSeams::global_ticks`: the lost-run sweep.
pub fn global_ticks() -> Vec<GlobalTickSeam> {
    vec![GlobalTickSeam {
        name: "decision_lost_run_sweep",
        pass: TickPass::AfterSchedules,
        tick: |deps, _now| Box::pin(decision::reconcile::sweep_tick(deps.db)),
    }]
}

/// The `decision_run` kind. `oxy-app`'s registry builds it only where the node has a
/// decision host; [`Refuses`] answers if it is ever built without one.
pub fn tasks() -> Vec<TaskSeam> {
    vec![TaskSeam {
        kind: DECISION_RUN_KIND,
        build: |deps| match deps.decision_host {
            // Each run in a child process (`oxy decision-run`), so no run's memory can take
            // the worker down; `OXY_DECISION_ISOLATION=inline` runs them in the worker.
            Some(host) => match decision::isolation::Isolation::from_env() {
                Ok(isolation) => Arc::new(
                    production_executor(
                        deps.db.clone(),
                        host.clone(),
                        deps.decision_ports.clone(),
                        deps.run_queue.clone(),
                    )
                    .isolated(isolation),
                ),
                Err(e) => Arc::new(Refuses(format!(
                    "cannot start decision runs in their own process: {e}"
                ))),
            },
            None => Arc::new(Refuses(
                "this node has no decision host to run a decision module on".into(),
            )),
        },
    }]
}

fn production_executor(
    db: sea_orm::DatabaseConnection,
    host: Arc<dyn oxy_surface_core::decision_seam::DecisionModuleHost>,
    ports: oxy_surface_core::decision_ports::DecisionPorts,
    run_queue: RecordQueue,
) -> DecisionRunExecutor {
    DecisionRunExecutor::new(
        db.clone(),
        host,
        Arc::new(AirhouseDetailSink::production()),
        Arc::new(SemanticEntityLister {
            db,
            ports: ports.clone(),
        }),
        ports,
    )
    .with_run_queue(run_queue)
}

/// The queue a decision run's Airdynamic records go on (`TaskDeps::run_queue`).
type RecordQueue = Arc<dyn agentic_core::run_queue::RunQueue<sea_orm::DatabaseTransaction>>;

/// `oxy decision-run`'s body: the run on stdin, in this process, as the worker would have
/// run it inline. `Err` is a child that could not run at all. The child writes the run's
/// terminal row, so it queues the run's Airdynamic records too, through `run_queue`.
pub async fn run_isolated_child(
    db: sea_orm::DatabaseConnection,
    host: Arc<dyn oxy_surface_core::decision_seam::DecisionModuleHost>,
    ports: oxy_surface_core::decision_ports::DecisionPorts,
    run_queue: RecordQueue,
) -> Result<(), String> {
    decision::isolation::child::run(production_executor(db, host, ports, run_queue)).await
}

/// Refuses every run, saying why: no isolate on this node, or no way to start a run's process.
struct Refuses(String);

#[async_trait::async_trait]
impl TaskExecutor for Refuses {
    async fn execute(&self, _: TaskAssignment) -> Result<ExecutingTask, String> {
        Err(self.0.clone())
    }
}

/// `ctx.math`'s starts and reads: the public routes' own start and poll view, as the app.
pub fn decision_runs(ports: DecisionPorts) -> Arc<dyn DecisionRuns> {
    Arc::new(Runs(ports))
}

struct Runs(DecisionPorts);

#[async_trait::async_trait]
impl DecisionRuns for Runs {
    async fn start_for_app(
        &self,
        db: &DatabaseConnection,
        start: DecisionRunStart,
    ) -> Result<Uuid, DecisionRunError> {
        decision::from_function::start_for_app(&self.0, db, start).await
    }

    async fn read_for_app(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        app_slug: &str,
        run_id: Uuid,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        decision::from_function::read_for_app(db, workspace_id, app_slug, run_id).await
    }

    async fn latest_for_app(
        &self,
        db: &DatabaseConnection,
        query: DecisionLatestRun,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        decision::from_function::latest_for_app(db, query).await
    }

    async fn detail_for_app(
        &self,
        db: &DatabaseConnection,
        query: DecisionDetailQuery,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        let sink = decision::detail_airhouse::AirhouseDetailSink::production();
        decision::from_function::detail_for_app(db, &sink, query).await
    }

    async fn read_live_for_app(
        &self,
        db: &DatabaseConnection,
        target: DecisionLiveTarget,
    ) -> Result<serde_json::Value, DecisionRunError> {
        decision::live_app::read_for_app(self.0.apps.as_ref(), db, target).await
    }

    async fn write_live_for_app(
        &self,
        db: &DatabaseConnection,
        target: DecisionLiveTarget,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, DecisionRunError> {
        decision::live_app::write_for_app(self.0.apps.as_ref(), db, target, body).await
    }
}

#[cfg(test)]
#[path = "../../../server/src/decision_ports.rs"]
#[allow(dead_code)]
mod decision_ports;
#[cfg(test)]
#[path = "../../../tooling/test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[cfg(test)]
#[path = "../../../tooling/test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[cfg(test)]
#[path = "../tests/integration/no_runtime.rs"]
mod no_runtime;
#[cfg(test)]
#[path = "../../../tooling/test-utils/harness/open_llm_gate.rs"]
mod open_llm_gate;
#[cfg(test)]
#[path = "../../../server/src/workspace_ports.rs"]
#[allow(dead_code)]
mod workspace_ports;
