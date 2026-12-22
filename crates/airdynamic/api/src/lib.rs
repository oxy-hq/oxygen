//! Airdynamic's adapters, mounted by `oxy-server`. [`control`] implements the engine's
//! control-plane ports over Oxy's Postgres: the run ledger and its lease, the compiled
//! definitions, the model registry, effects and the clock. None of them stores an org fact
//! (no entity key, no measured value); those live in the workspace's Airhouse, where
//! [`store`] implements the engine's `AirhouseStore`, schema `oxy_airdynamic`.
//!
//! [`workspace_routes`] + [`workspace_route_roles`] are the `SurfaceSeams::workspace` seam,
//! merged inside the `/{workspace_id}` nest (plan S15), so the role guards read the workspace
//! middleware's extensions. Every route is FleetOk: Postgres, Airhouse or an enqueue.

#![recursion_limit = "256"]

pub mod api;
pub mod builds;
pub mod control;
pub mod gate_replay;
pub mod gate_task;
pub mod module;
mod read;
pub mod record;
pub mod record_task;
pub mod schedule;
pub mod score_task;
pub mod semantic;
pub mod store;

pub use api::AirdynamicState;
pub use control::{
    LEASE_SECS, PostgresDefinitionStore, PostgresEffectSink, PostgresModelRegistry,
    PostgresRunLedger, SystemClock,
};
pub use module::{HostModuleRunner, ModuleLimits, store_key};
pub use record::HttpPredictionRecorder;
pub use record_task::{
    AIRDYNAMIC_RECORD_KIND, RecordExecutor, RecordReport, production_record_ports, record_command,
    record_policy,
};
pub use score_task::{
    AIRDYNAMIC_SCORE_KIND, ScoreExecutor, ScorePayload, enqueue_score, production_ports,
    score_policy,
};
pub use semantic::SemanticStageReader;
pub use store::{AirhouseSql, LiveAirhouse, LiveAirhouseStore, StoreError};

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use oxy_shared::fleet_role::RouteRoleDecl;

// The handler modules under the names the route table names them by: the route-catalog
// walker (`crates/infrastructure/route-catalog/build_route_catalog.rs`) resolves
// `module::handler` through a file's imports.
use api::{builds_api, read as read_api, record as record_api, rescore as rescore_api};

/// The body limit of the write routes: 10,000 rows with their quantiles and features fit,
/// so the rows cap (413 `airdynamic_too_many_rows`) is what a caller meets, not this.
pub(crate) const WRITE_BODY_LIMIT: usize = 32 * 1024 * 1024;

/// The body limit of a build publish: the largest module, [`builds::MAX_MODULE_BYTES`], and
/// a MiB for its world file and the JSON around them.
pub(crate) const PUBLISH_BODY_LIMIT: usize = builds::MAX_MODULE_BYTES + 1024 * 1024;

/// The workspace-scoped routes, relative to `/{workspace_id}`, over the production state:
/// the process's Airhouse and the system clock. `apps` is the custom-app domain's port a
/// build needs: who may publish, and the build store.
pub fn workspace_routes(
    platform: oxy_access::PlatformDatabase,
    task_queue: std::sync::Arc<
        dyn agentic_core::task_queue::TaskQueue<sea_orm::DatabaseTransaction>,
    >,
    apps: std::sync::Arc<dyn oxy_surface_core::decision_ports::DecisionApps>,
) -> Router {
    routes(AirdynamicState::production(platform, task_queue, apps))
}

/// [`workspace_routes`] over `state`.
pub fn routes(state: AirdynamicState) -> Router {
    Router::new()
        .merge(read_routes())
        .merge(write_routes())
        .merge(publish_routes())
        .with_state(state)
}

/// The read routes: worlds, scores, coverage and data checks. Open on previews (reads only).
fn read_routes() -> Router<AirdynamicState> {
    Router::new()
        .route("/airdynamic/worlds", get(read_api::get_worlds))
        .route("/airdynamic/worlds/{world}", get(read_api::get_world))
        .route(
            "/airdynamic/worlds/{world}/scores",
            get(read_api::get_scores),
        )
        .route(
            "/airdynamic/worlds/{world}/coverage",
            get(read_api::get_coverage),
        )
        .route(
            "/airdynamic/worlds/{world}/checks",
            get(read_api::get_checks),
        )
        .route(
            "/airdynamic/worlds/{world}/builds",
            get(builds_api::get_builds),
        )
}

/// The HTTP producer and the manual rescore, refused on previews
/// (`preview_read_only::REFUSED`).
fn write_routes() -> Router<AirdynamicState> {
    Router::new()
        .route(
            "/airdynamic/worlds/{world}/predictions",
            post(record_api::post_predictions),
        )
        .route(
            "/airdynamic/worlds/{world}/decisions",
            post(record_api::post_decisions),
        )
        .route(
            "/airdynamic/worlds/{world}/rescore",
            post(rescore_api::post_rescore),
        )
        .layer(DefaultBodyLimit::max(WRITE_BODY_LIMIT))
}

/// Publish and promote of a module world's builds: refused to a sandbox agent and on previews,
/// and only for a caller with the org's app-publish authority. The publish body may carry a
/// module of [`builds::MAX_MODULE_BYTES`].
fn publish_routes() -> Router<AirdynamicState> {
    // The limit layers the routes above it only: a promote's body is a build id.
    Router::new()
        .route(
            "/airdynamic/worlds/{world}/builds",
            post(builds_api::post_build),
        )
        .layer(DefaultBodyLimit::max(PUBLISH_BODY_LIMIT))
        .route(
            "/airdynamic/worlds/{world}/promote",
            post(builds_api::post_promote),
        )
}

/// The routes in [`workspace_routes`] that may not take the FleetOk default: none. Every
/// route reads Postgres or Airhouse, writes Airhouse, or enqueues; none touches a working
/// copy.
pub fn workspace_route_roles() -> &'static [RouteRoleDecl] {
    &[]
}

/// The `airdynamic_score`, `airdynamic_record` and `airdynamic_gate` kinds, for
/// `SurfaceSeams::tasks`: each executor over the production ports, the score task's and the
/// gate's workspace semantic model coming from the node's decision ports and their world
/// modules from the node's world host (none on a node that runs no V8: a module world's run
/// is then refused, and its gate is retried with no verdict).
pub fn tasks() -> Vec<oxy_surface_core::seams::TaskSeam> {
    vec![
        oxy_surface_core::seams::TaskSeam {
            kind: AIRDYNAMIC_SCORE_KIND,
            build: |deps| {
                let ports = production_ports(
                    deps.db.clone(),
                    deps.decision_ports.semantics.clone(),
                    deps.world_host.cloned(),
                );
                std::sync::Arc::new(ScoreExecutor::new(ports))
            },
        },
        oxy_surface_core::seams::TaskSeam {
            kind: AIRDYNAMIC_RECORD_KIND,
            build: |deps| {
                let defs = PostgresDefinitionStore::new(deps.db.clone());
                let ports = production_record_ports(deps.db.clone());
                std::sync::Arc::new(RecordExecutor::new(ports, std::sync::Arc::new(defs)))
            },
        },
        oxy_surface_core::seams::TaskSeam {
            kind: gate_task::AIRDYNAMIC_GATE_SOURCE_TYPE,
            build: |deps| {
                let ports = gate_task::production_gate_ports(
                    deps.db.clone(),
                    deps.decision_ports.semantics.clone(),
                    deps.world_host.cloned(),
                );
                std::sync::Arc::new(gate_task::GateExecutor::new(ports))
            },
        },
    ]
}

/// The singleton tick `SurfaceSeams::global_ticks` runs each pass: score schedules, reconciled
/// from the compiled definitions and fired exactly once across replicas by a CAS on
/// `airdynamic_schedules.next_run_at`.
pub fn global_ticks() -> Vec<oxy_surface_core::seams::GlobalTickSeam> {
    vec![oxy_surface_core::seams::GlobalTickSeam {
        name: "airdynamic_score",
        pass: oxy_surface_core::seams::TickPass::AfterSchedules,
        tick: |deps, now| Box::pin(schedule::tick(deps, now)),
    }]
}
