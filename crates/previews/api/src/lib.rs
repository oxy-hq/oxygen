//! Workspace previews' surface: staff open a branch of a workspace on the real
//! product, against real data, without the branch being live. The design is
//! in `oxy-app`'s `server::previews` module doc and
//! `internal-docs/workspace-previews.md`.
//!
//! This crate is the upper half, moved out of `oxy-app` on 2026-11-14:
//!
//! - the `/{workspace_id}/previews` routes ([`routes`], [`handlers`]) and the
//!   create / refresh / delete logic behind them ([`service`], [`revisions`]);
//! - the Airway change check ([`analyze`], [`checks`]), the transform compares
//!   ([`compare`]), Airway samples ([`sample`]) and preview-schema drops
//!   ([`drop`]) — four task kinds ([`tasks`]);
//! - the held runs' submit and read-back ([`runs`]);
//! - the TTL sweep that queues drops and compares ([`maintenance`],
//!   [`background`]);
//! - since 2026-11-16, the staging branch compile's two routes
//!   ([`compile_staging`], [`workspace_routes`]): `oxyc publish
//!   --semantic-branch` and `oxyc compile` compile a branch into a revision
//!   that is never promoted, through the same `compile_request` a preview's
//!   create and refresh use. They sit inside the workspace tree, not beside it;
//! - since the admin split's PR 6, the staff console's compile operator surface
//!   ([`admin`], `/api/admin/compiles/*`), nested beside `/admin` through
//!   `SurfaceSeams::admin_nests` ([`admin_nests`]);
//! - since depth E4 (2026-11-29), the workspace's Airhouse behind the preview
//!   Airhouse port the workspace runtime defines ([`airhouse_ports`]:
//!   `WorkspaceAirhouse`, which `oxy-server` wires into every preview-run
//!   resolver), and its in-process DuckDB stand-in (`airhouse_duckdb`, a test
//!   double never wired into the server).
//!
//! The lower half sits below this crate, because the workspace runtime and the
//! middleware read it: the registry and its DDL, the namespace, the sources,
//! and the run queue in `oxy-previews` (`queue`: the queue step, the
//! change-check enqueue the compile worker calls, the run lifecycle, and the
//! per-pass sweep the global driver runs inline — rows only, all of it); the
//! preview pin, the read-only guard, the run platform (`preview_runtime`) and
//! the preview Airhouse connector and its port in `oxy-workspace-runtime`; the compile request in
//! `oxy-compile-runtime`.
//! Nothing below may name this crate; `oxy-app` refuses to start without its
//! task kinds and its maintenance job (`PREVIEW_TASK_KINDS`,
//! `PREVIEW_BACKGROUND_JOBS`); the Airway sample's executor needs the driver
//! ports, so `oxy-server` registers it on every driver itself (B4).
//!
//! Every route is FleetOk: creating and refreshing ask GitHub where the branch
//! is and queue a compile of that commit, and the rest touch only Postgres.

// The same headroom every surface crate takes (see
// `crates/server/src/recursion_limit_guard.rs`).
#![recursion_limit = "256"]

pub mod admin;
/// Test stand-in for Airhouse; never wired into the server (see its module doc).
#[doc(hidden)]
pub mod airhouse_duckdb;
pub mod airhouse_ports;
pub mod analyze;
pub mod checks;
pub mod compare;
pub mod compile_staging;
pub mod ddl_airhouse;
pub mod drop;
pub mod handlers;
pub mod maintenance;
pub mod ports;
/// [`preview_runtime::PreviewRunResolver`], the global-run driver's
/// `RunPlatformResolver` for preview-owned roots (up from the workspace
/// runtime in depth E6).
pub mod preview_runtime;
pub mod revisions;
pub mod runs;
pub mod sample;
pub mod service;
mod state;

use std::sync::Arc;

use axum::Router;
use axum::routing::{get, post};
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};
use oxy_surface_core::seams::{BackgroundSeam, TaskSeam};

pub use admin::admin_nests;
pub use state::{PreviewPorts, PreviewsState};

/// A `RunQueue` port's error as the `DbErr` the durable adapter wraps, so a
/// caller answers and logs as it did when it wrote the rows itself (ac1f-5).
/// Any other source keeps its run id in the message.
pub(crate) fn run_queue_db_err(e: agentic_core::run_queue::RunQueueError) -> sea_orm::DbErr {
    let agentic_core::run_queue::RunQueueError { run_id, source } = e;
    match source.downcast::<sea_orm::DbErr>() {
        Ok(db) => *db,
        Err(other) => sea_orm::DbErr::Custom(format!("run queue, run {run_id}: {other}")),
    }
}

/// The previews routes, relative to `/{workspace_id}/previews`.
///
/// Mounted BESIDE the workspace tree rather than inside it, behind the access
/// check alone (`workspace_access_middleware`), through
/// `SurfaceSeams::previews`. Two reasons: the full workspace middleware
/// resolves a revision and builds a workspace manager for `?branch=`, and here
/// `?branch=` names the preview being deleted or refreshed, not a working copy
/// to read; and a request carrying the preview header must still be able to
/// manage previews, which the read-only guard inside `workspace_middleware`
/// would refuse.
///
/// Concrete over its own state (domain S1), applied here: `oxy-server` builds
/// [`PreviewsState`] from `AppState` at the mount (`state_seams`).
pub fn routes(state: PreviewsState) -> Router {
    Router::new()
        .route(
            "/",
            post(handlers::create_preview)
                .get(handlers::list_previews)
                .delete(handlers::delete_preview),
        )
        .route("/refresh", post(handlers::refresh_preview))
        // Postgres only (the analyze row and its run outcome): any replica.
        .route("/checks", get(handlers::get_checks))
        // Held procedure dry runs: the handlers write and read rows; the run
        // itself executes on the worker fleet. Any replica.
        .route("/runs", post(handlers::start_run).get(handlers::list_runs))
        .route("/runs/{run_id}", get(handlers::get_run))
        // Airway samples' sandbox companies: rows only. Any replica.
        .route(
            "/sources",
            get(handlers::list_sources).put(handlers::put_source),
        )
        .with_state(state)
}

/// Every path in [`routes`], FleetOk for every method, as `route_fleet`
/// declared them in `oxy-app`: create and refresh look the branch up on GitHub
/// and queue a compile of that commit (no working copy), and the rest read or
/// write Postgres rows only — viewing a preview's checks or runs must not need
/// the ide.
pub fn route_roles() -> &'static [RouteRoleDecl] {
    const fn fleet(path: &'static str) -> RouteRoleDecl {
        RouteRoleDecl {
            method: "*",
            path,
            role: RouteRole::FleetOk,
        }
    }
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/"),
        fleet("/refresh"),
        fleet("/checks"),
        fleet("/runs"),
        fleet("/runs/{run_id}"),
        fleet("/sources"),
    ];
    ROLES
}

/// The workspace seam's share: merged INSIDE `/api/{workspace_id}` (both
/// modes), where `build_workspace_routes` mounted them, so they keep the
/// workspace middleware, the subscription guard and the preview read-only
/// refusal keyed on `/compile/staging`. Unlike [`routes`], which sits beside
/// that tree.
///
/// Staging branch compile for a custom-app draft build to pin
/// (`oxyc publish --semantic-branch`). The POST asks GitHub where the
/// branch is and queues a compile of that commit; the status reads
/// Postgres. Both FleetOk. A branch GitHub does not have is refused
/// with the reason.
///
/// Over [`PreviewsState`] as [`routes`] is, applied here.
pub fn workspace_routes(state: PreviewsState) -> Router {
    Router::new()
        .route(
            "/compile/staging",
            post(compile_staging::enqueue_staging_compile),
        )
        .route(
            "/compile/staging/status",
            get(compile_staging::staging_compile_status),
        )
        .with_state(state)
}

/// Pod placement for [`workspace_routes`], relative to the workspace tree:
/// the two rows `oxy-app`'s `route_fleet` declared, method `*`, FleetOk. No
/// working copy is read: the POST compiles the commit GitHub has (a branch
/// only a working copy has is replayed to the Factory), the status is a
/// Postgres read.
pub fn workspace_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        RouteRoleDecl {
            method: "*",
            path: "/compile/staging",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "*",
            path: "/compile/staging/status",
            role: RouteRole::FleetOk,
        },
    ];
    ROLES
}

/// One of the four task kinds previews queue, with its executor: the schema
/// drop. The change check, the compare and the Airway sample are
/// `oxy-server`'s `drivers::driver_tasks`'. Each was
/// registered in `oxy-app`'s driver registry until 2026-11-14; a node without
/// one fails the task as an unknown kind rather than running anything as
/// production.
pub fn tasks() -> Vec<TaskSeam> {
    vec![
        // The TTL drop, queued by `maintenance`. Drops only schemas a registry
        // row claimed by the run vouches for, through a system Writer that
        // sends fixed DDL.
        TaskSeam {
            kind: drop::PREVIEW_SCHEMA_DROP_KIND,
            build: |deps| Arc::new(drop::PreviewSchemaDropExecutor::airhouse(deps.db.clone())),
        },
        // The Airway change check and the compare are not here either: each
        // reads the workspace's Airhouse through the previews' context port
        // (`ports::PreviewContexts`), which a seam cannot carry, so
        // `oxy-server` registers them on every driver itself
        // (`drivers::driver_tasks`, domain S3-7), as it does the sample.
        // An Airway sample, queued by the run queue's step, is not here: its
        // executor starts the sample through the airway driver port, which a
        // seam cannot carry, so `oxy-server` registers it on every driver
        // itself (`drivers::driver_tasks`, depth agentic-4 B4).
    ]
}

/// The TTL sweep: claim the registry rows of expired preview schemas and queue
/// their `preview_schema_drop` tasks, and queue compares of finished builds.
/// Only writes rows; runs regardless of `--no-workers`, idempotent across
/// replicas, as when `oxy-app`'s router started it.
pub fn background() -> Vec<BackgroundSeam> {
    vec![BackgroundSeam {
        name: "preview_maintenance",
        start: |deps| {
            maintenance::spawn(
                maintenance::MaintenanceConfig::from_env(),
                Arc::clone(deps.run_queue),
            );
            None
        },
    }]
}

#[cfg(test)]
#[path = "../../../tooling/test-utils/harness/durable_run_queue.rs"]
mod durable_run_queue;

/// The shared DB harness (`oxy_test_utils::db`) with the runtime migrator.
#[cfg(test)]
mod test_support {
    pub(crate) use oxy_test_utils::db::SKIP_MSG;

    /// [`oxy_test_utils::db::test_db`] with the runtime migrator.
    pub(crate) async fn test_db() -> Option<sea_orm::DatabaseConnection> {
        oxy_test_utils::db::test_db::<agentic_runtime::migration::RuntimeMigrator>().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Persisted contract: these strings are in `agentic_task_queue` rows.
    #[test]
    /// Less the Airway sample since depth agentic-4 B4, and the change check
    /// and compare since domain S3-7, which `oxy-server` registers with the
    /// ports a seam cannot carry; their strings are held below.
    fn the_task_kinds_are_the_one_the_fleet_knows_on_the_seam() {
        let kinds: Vec<&str> = tasks().iter().map(|t| t.kind).collect();
        assert_eq!(kinds, ["preview_schema_drop"]);
        assert_eq!(sample::PREVIEW_AIRWAY_SAMPLE_KIND, "preview_airway_sample");
        assert_eq!(analyze::PREVIEW_ANALYZE_KIND, "preview_analyze");
        assert_eq!(compare::PREVIEW_COMPARE_KIND, "preview_compare");
    }

    /// Moved from `oxy-app`'s `role_manifest_tests` with the routes. Asked of
    /// the declarations, not of `classify`: an undeclared path classifies
    /// FleetOk by default, so a dropped declaration would still pass there.
    #[test]
    fn every_previews_route_is_declared_fleet_ok() {
        let declared: Vec<(&str, &str, RouteRole)> = route_roles()
            .iter()
            .map(|d| (d.method, d.path, d.role))
            .collect();
        let want: Vec<(&str, &str, RouteRole)> = [
            "/",
            "/refresh",
            "/checks",
            "/runs",
            "/runs/{run_id}",
            "/sources",
        ]
        .into_iter()
        .map(|p| ("*", p, RouteRole::FleetOk))
        .collect();
        assert_eq!(declared, want);
    }

    /// Moved from `oxy-app`'s `role_manifest_tests::
    /// compiling_a_branch_for_a_staging_build_is_fleet_ok` with the routes.
    /// Staging a branch for a custom-app build looks the branch up on GitHub
    /// and queues a compile of that commit; no working copy is read, so it
    /// must not need the ide. Declared, not defaulted: an undeclared path
    /// answers FleetOk too, so each path must be DECLARED, FleetOk for every
    /// method, and classify that way.
    #[test]
    fn compiling_a_branch_for_a_staging_build_is_fleet_ok() {
        use oxy_surface_core::pods::role_manifest::declared_role_in;
        let ws = "d9830be4-c6a4-4f89-11d3-9a0c0305e82c";
        let decls: Vec<_> = workspace_route_roles()
            .iter()
            .map(|d| (d.method, format!("/api/{{workspace_id}}{}", d.path), d.role))
            .collect();
        for path in ["/compile/staging", "/compile/staging/status"] {
            let declared: Vec<_> = workspace_route_roles()
                .iter()
                .filter(|d| d.path == path)
                .map(|d| (d.method, d.role))
                .collect();
            assert!(!declared.is_empty(), "{path} is declared");
            assert!(
                declared.iter().all(|d| *d == ("*", RouteRole::FleetOk)),
                "{path} is FleetOk for every method: {declared:?}"
            );
            for method in ["GET", "POST"] {
                let uri = format!("/api/{ws}{path}");
                assert_eq!(
                    declared_role_in(&decls, method, &uri),
                    Some(RouteRole::FleetOk),
                    "{method} {uri}"
                );
            }
        }
    }

    /// Both routes are mounted where the declarations say. TRACE, which neither
    /// takes, answers 405 from a mounted path and 404 from an unmounted one,
    /// without running a handler.
    #[tokio::test]
    async fn the_staging_compile_routes_are_mounted() {
        use axum::body::Body;
        use axum::http::{Method, Request, StatusCode};
        use tower::ServiceExt;
        let router = workspace_routes(PreviewsState {
            compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(
                std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
            ),
            platform: crate::workspace_ports::platform_db(),
            run_queue: crate::durable_run_queue::run_queue_arc(),
            airway: agentic_pipeline::drivers::PipelineDrivers::detached().airway,
        });
        for (uri, want) in [
            ("/compile/staging", StatusCode::METHOD_NOT_ALLOWED),
            ("/compile/staging/status", StatusCode::METHOD_NOT_ALLOWED),
            ("/compile/nothing-mounts-this", StatusCode::NOT_FOUND),
        ] {
            let got = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::TRACE)
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
                .status();
            assert_eq!(got, want, "{uri}");
        }
    }
}

#[cfg(test)]
#[path = "../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;
