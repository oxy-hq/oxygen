//! The experiments HTTP surface: pre-registered experiments, and the declared
//! worlds (simulations) a workspace's model is run against.
//!
//! One bounded context, one crate (`internal-docs/domain-boundaries.md` S1).
//! [`experiment`] is the host half of experiments — pricing, registration, the
//! tick that advances a run, read-back and guardrails, the sealed estimate, the
//! interim reading, write-back; [`simulation`] is the simulation runner's host
//! half (the throwaway world directory, the probe, the run store); [`api`] is
//! the thin handlers over both. `oxy-experiment` owns the file, its refusals and
//! the calendar; `oxy-simulation` owns the loop; airlayer's `engine::experiment`
//! owns the statistics. This crate is the seam between those and Postgres, the
//! warehouse and the task queue — which is why it is a surface over
//! `oxy-app` and not a module of `oxy-experiment`, which stays pure.
//!
//! Two seams into the `oxy-server` composition root:
//!
//! * [`workspace_routes`] + [`workspace_route_roles`] — `SurfaceSeams::workspace`,
//!   merged INSIDE the `/{workspace_id}` nest, so the handlers inherit the auth
//!   stack and `workspace_middleware` exactly as they did in `oxy-app`'s
//!   `build_workspace_routes`. Every route is FleetOk — Postgres rows, the
//!   compile boundary, or an enqueue.
//! * [`global_ticks`] — `SurfaceSeams::global_ticks`: `tick_experiments`, which
//!   the singleton global driver runs each pass beside the schedule ticks;
//!   exactly-once across replicas by the CAS on `experiment_runs.next_check_at`.
//!
//! The five `TaskSpec::Custom` kinds the worker fleet runs for this context
//! (a simulation run, the price job, the read-back check, the estimate, the
//! interim reading) are registered by `oxy-server`
//! (`crates/server/src/experiment_seams.rs`): their executors open the
//! workspace through [`ports::ExperimentPorts`], whose adapters only the
//! composition root can build.
//!
//! Platform runtime comes from the crates that hold it: the role guards from
//! `oxy-access`; the workspace opened at its promoted revision and its
//! system runner through this crate's own port ([`ports::ExperimentWorkspaces`],
//! domain S3-3), and the warehouse executor through the metric-executor port
//! (`oxy-workspace-request`), both implemented by `oxy-server` over the
//! workspace runtime; the seams from `oxy-surface-core`. It has no normal
//! dependency on `oxy-app` (only its tests do). The metric-tree logic it
//! uses comes from `oxy-metric-monitoring`; it has no `BACKLOG` row in
//! `crates/tooling/guards/tests/integration/surface_contract.rs`. `oxy-app` never depends
//! back on it.

// Laying out the handler futures (SeaORM 2.0 query types under the workspace
// middleware stack) takes more than rustc's default query depth of 128 at
// opt-level 3, like every other surface crate. Raised before it overflows there.
#![recursion_limit = "256"]

pub mod api;
pub mod experiment;
pub mod ports;
pub mod simulation;
pub mod task_queue;

use axum::Router;
use axum::extract::FromRef;
use axum::routing::{get, post};
use oxy_shared::fleet_role::RouteRoleDecl;
use oxy_surface_core::seams::{GlobalTickSeam, TickPass};

// The handler modules under the names the route table names them by: the
// route-catalog walker (`crates/infrastructure/route-catalog/build_route_catalog.rs`) resolves
// `module::handler` through a file's imports, as it did for `oxy-app`'s router.
use api::{experiment as experiment_api, simulation as simulation_api};

/// The workspace-scoped routes, relative to `/{workspace_id}`: declared worlds
/// and their runs, then experiments. Moved out of `oxy-app`'s
/// `build_workspace_routes` with their paths unchanged.
///
/// The simulation reads come from the compile boundary (`simulation_definitions`)
/// and Postgres (`simulation_run*`); the POST only enqueues a `TaskSpec`. A run
/// DOES touch local disk — a per-run `TempDir` — but on the worker, never in a
/// handler, which is the whole reason it is queued work rather than a spawn.
/// The profit race is a `workspace_id`-scoped join of `simulation_runs` onto
/// `simulation_run_periods` and nothing else.
///
/// Experiments are records. Every route reads or writes Postgres (`experiments`,
/// `experiment_designs`, `experiment_proposals`, `experiment_runs`,
/// `experiment_results`, `experiment_interims`) or enqueues a `TaskSpec`; the
/// warehouse queries run on the worker, so the POSTs are FleetOk like the
/// simulation POST. The one exception is write-back apply — see
/// [`workspace_route_roles`].
///
/// Concrete over its own state (domain S1): [`ExperimentState`], applied here,
/// so the router never names `AppState`.
pub fn workspace_routes(
    platform: oxy_access::PlatformDatabase,
    queue: task_queue::ExperimentQueue,
) -> Router {
    Router::new()
        .merge(declared_world_routes())
        .merge(experiment_record_routes())
        .with_state(ExperimentState { platform, queue })
}

/// The routes' state: the platform database port the `Experiment*` role guards
/// read their facts through, and the queue the POSTs enqueue their tasks on.
#[derive(Clone)]
pub struct ExperimentState {
    pub platform: oxy_access::PlatformDatabase,
    pub queue: task_queue::ExperimentQueue,
}

impl FromRef<ExperimentState> for oxy_access::PlatformDatabase {
    fn from_ref(state: &ExperimentState) -> Self {
        state.platform.clone()
    }
}

impl FromRef<ExperimentState> for task_queue::ExperimentQueue {
    fn from_ref(state: &ExperimentState) -> Self {
        state.queue.clone()
    }
}

/// The declared worlds and their runs, in [`workspace_routes`].
fn declared_world_routes() -> Router<ExperimentState> {
    Router::new()
        .route("/simulations", get(simulation_api::list_simulations))
        .route(
            "/simulations/validate",
            post(simulation_api::validate_simulation),
        )
        .route("/simulations/runs", get(simulation_api::list_runs))
        .route("/simulations/runs/{run_id}", get(simulation_api::get_run))
        .route(
            "/simulations/{name}/runs",
            post(simulation_api::enqueue_run),
        )
        .route(
            "/simulations/{name}/race",
            get(simulation_api::get_profit_race),
        )
}

/// The experiments, in [`workspace_routes`].
fn experiment_record_routes() -> Router<ExperimentState> {
    Router::new()
        .route(
            "/experiments",
            get(experiment_api::list_experiments).post(experiment_api::create_experiment),
        )
        .route(
            "/experiments/{name}/design",
            get(experiment_api::get_design).put(experiment_api::put_design),
        )
        .route(
            "/experiments/{name}/duplicate",
            post(experiment_api::duplicate_experiment),
        )
        .route(
            "/experiments/{name}/proposals/{proposal_id}/use",
            post(experiment_api::use_proposal),
        )
        .route(
            "/experiments/{name}/register",
            post(experiment_api::post_register),
        )
        .route(
            "/experiments/{name}/retrospective",
            post(experiment_api::post_retrospective),
        )
        .route(
            "/experiments/{name}/price",
            post(experiment_api::post_price),
        )
        .route(
            "/experiments/{name}/proposals",
            get(experiment_api::list_proposals),
        )
        // The GET reads `experiment_runs` / `experiment_flips`; the abort records
        // one flag that the global driver's tick actuates.
        .route("/experiments/{name}/run", get(experiment_api::get_run))
        .route("/experiments/{name}/abort", post(experiment_api::abort_run))
        // The sealed report: two Postgres reads; the 409 is decided in the
        // handler, on the run's state.
        .route(
            "/experiments/{name}/result",
            get(experiment_api::get_result),
        )
        // The interim reading of a run in progress: a Postgres read, and a POST
        // that enqueues an `experiment_interim` TaskSpec.
        .route(
            "/experiments/{name}/interim",
            get(experiment_api::get_interim).post(experiment_api::post_interim),
        )
}

/// The routes in [`workspace_routes`] that may not take the FleetOk default:
/// none. Every route here is Postgres, the compile boundary or an enqueue.
/// Relative to `/{workspace_id}`; `oxy-server` merges this crate inside the
/// workspace nest. Write-back apply, the one IdeOnly route, was removed with
/// the IDE.
pub fn workspace_route_roles() -> &'static [RouteRoleDecl] {
    &[]
}

/// The singleton work the global driver runs for this context each pass, for
/// `SurfaceSeams::global_ticks`: the experiment tick, which advances every due
/// run this replica claims (registration is an explicit action, never the
/// tick's). Exactly-once across replicas by the CAS on
/// `experiment_runs.next_check_at`, so several eligible nodes running it is safe.
pub fn global_ticks() -> Vec<GlobalTickSeam> {
    vec![GlobalTickSeam {
        name: "experiment_tick",
        pass: TickPass::AfterSchedules,
        tick: |deps, now| {
            Box::pin(experiment::tick::tick_experiments(
                deps.db,
                deps.task_queue.as_ref(),
                now,
            ))
        },
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seam routes compose on their own: axum rejects a colliding path
    /// eagerly on `.route`, which would otherwise surface only as a boot panic.
    #[test]
    fn the_workspace_routes_compose() {
        let _: Router<()> = workspace_routes(
            crate::workspace_ports::platform_db(),
            std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
        );
    }

    /// Every route is mounted — the half of "declared by a mount" that the
    /// classification test (`oxy-server`'s
    /// `tests/integration/route_roles/experiment.rs`) cannot see (an
    /// unmounted path classifies FleetOk by default). Driven through the router
    /// nested at `/{workspace_id}` as `oxy-server` nests it, with no middleware
    /// and no database: whatever each route answers — an extractor rejection, a
    /// connection error — it is never axum's unmatched-route fallback (an empty
    /// 404) or a 405, which is what a dropped or misspelled mount answers.
    #[tokio::test]
    async fn every_route_is_mounted() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;

        let router: Router<()> = Router::new().nest(
            "/{workspace_id}",
            workspace_routes(
                crate::workspace_ports::platform_db(),
                std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
            ),
        );
        let ws = uuid::Uuid::nil();
        let id = uuid::Uuid::nil();
        for (method, path) in [
            ("GET", format!("/{ws}/simulations")),
            ("POST", format!("/{ws}/simulations/validate")),
            ("GET", format!("/{ws}/simulations/runs")),
            ("GET", format!("/{ws}/simulations/runs/{id}")),
            ("POST", format!("/{ws}/simulations/flat/runs")),
            ("GET", format!("/{ws}/simulations/flat/race")),
            ("GET", format!("/{ws}/experiments")),
            ("POST", format!("/{ws}/experiments")),
            ("GET", format!("/{ws}/experiments/promo_pilot/design")),
            ("PUT", format!("/{ws}/experiments/promo_pilot/design")),
            ("POST", format!("/{ws}/experiments/promo_pilot/duplicate")),
            (
                "POST",
                format!("/{ws}/experiments/promo_pilot/proposals/{id}/use"),
            ),
            ("POST", format!("/{ws}/experiments/promo_pilot/register")),
            (
                "POST",
                format!("/{ws}/experiments/promo_pilot/retrospective"),
            ),
            ("POST", format!("/{ws}/experiments/promo_pilot/price")),
            ("GET", format!("/{ws}/experiments/promo_pilot/proposals")),
            ("GET", format!("/{ws}/experiments/promo_pilot/run")),
            ("POST", format!("/{ws}/experiments/promo_pilot/abort")),
            ("GET", format!("/{ws}/experiments/promo_pilot/result")),
            ("GET", format!("/{ws}/experiments/promo_pilot/interim")),
            ("POST", format!("/{ws}/experiments/promo_pilot/interim")),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(&path)
                .body(Body::empty())
                .unwrap();
            let response = router
                .clone()
                .oneshot(request)
                .await
                .expect("router responded");
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), 1 << 20)
                .await
                .unwrap_or_default();
            assert_ne!(
                status,
                StatusCode::METHOD_NOT_ALLOWED,
                "{method} {path} is mounted for a different method"
            );
            assert!(
                !(status == StatusCode::NOT_FOUND && body.is_empty()),
                "{method} {path} is not mounted — the router fell through"
            );
        }
    }

    #[test]
    fn the_tick_is_handed_over_by_name() {
        assert_eq!(global_ticks().len(), 1);
        assert_eq!(global_ticks()[0].name, "experiment_tick");
    }
}

#[cfg(test)]
#[path = "../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;
