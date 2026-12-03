//! The world-model app's HTTP surface: the live event feed, foot traffic,
//! competitors and the LLM proxy the standalone world-model app calls, and the
//! IDE's World Model Graph and peer cohorts (Pending 8 in
//! `internal-docs/domain-boundaries.md`).
//!
//! Two trees mount it, as they mounted these handlers when they lived in
//! `oxy-app`'s `build_workspace_routes` and `build_external_workspace_routes`:
//!
//! - [`workspace_routes`] rides the workspace seam, merged INSIDE the
//!   `/api/{workspace_id}` nest, so it inherits the session auth stack and
//!   `workspace_middleware`.
//! - [`external_routes`] rides the external seam, merged into the curated
//!   `/external/api/{workspace_id}` tree before its API-key-only auth, wide-open
//!   CORS and workspace context layers. It is the same seven routes plus the LLM
//!   proxy, which only standalone apps call.
//!
//! Both trees also carry the UniFi camera list and the weather tiles and
//! readings ([`video`]: `/world-model/cameras`, `/world-model/weather/*`),
//! out of `oxy-app`'s `server/api/video.rs` since 2026-11-15, where both
//! builders mounted them with `route_fleet`.
//!
//! Every route is FleetOk: the feed reads Postgres, foot traffic, competitors,
//! the camera list and the weather call their vendors (and read `foot_traffic_by_store.yml` through
//! the compile boundary), the proxy calls Anthropic with the workspace's key,
//! and the graph and cohort routes read the semantic model through the compile
//! boundary (working copy second, where the node holds one) and run on the
//! workspace's warehouses.
//!
//! The live feed's write half is `oxy_world_model::live_feed`, below `oxy-app`,
//! because the camera-domain bridge publishes from `oxy-cameras`' sink. The read
//! half is here: the per-pod buses, the tailer that fills them from
//! `world_model_events`, the reaper, and the SSE route. [`background`] starts the
//! tailer and the reaper, and registers the camera-domain bridge.
//!
//! The Toast POS webhook ([`toast_webhook`], `POST /webhooks/toast/orders`), the
//! feed's order publisher, is here too since 2026-11-15 (out of `oxy-app`'s
//! `server/api/webhooks/toast.rs`). It rides the public seam beside the
//! customer-app twins: Toast carries no user credential, so the handler
//! verifies the delivery's HMAC against the workspace's configured secret.
//!
//! The World Model *Graph* (`/semantic/world-model*`, [`graph`]) and peer
//! cohorts (`/semantic/cohort`, [`cohort`]) ride the workspace tree only. Their
//! cores are `oxy_world_model::{graph, cohort}`, shared with their customer-app
//! twins ([`customer_app`]: `/projects/{project_id}/semantic/{world-model*,cohort}`),
//! which ride the public seam behind the customer-app gate.

// The same headroom every surface crate takes (see
// `crates/server/src/recursion_limit_guard.rs`): an async handler's future can
// exceed rustc's default query depth in the `--release` image build only.
#![recursion_limit = "256"]

mod apps_helpers;
mod camera_bridge;
pub mod cohort;
mod competitors;
pub mod customer_app;
pub mod events;
mod foot_traffic;
mod foot_traffic_seed;
pub mod graph;
mod llm_proxy;
pub mod ports;
mod runtime_pool;
mod sse;
mod state;
// `pub` for its compile-boundary integration test, which drives
// `load_toast_config` directly.
pub mod toast_webhook;
// `pub` as it was in `oxy-app`: `spawn_camera_watcher` has no caller today, and
// a private module would turn the move into a dead-code warning.
pub mod video;

use axum::Router;
use axum::routing::{get, post};
use oxy_app_core::seams::BackgroundSeam;
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};

pub use runtime_pool::{Executors, ScanInputs, Sql};
pub use state::WorldModelState;

/// The seven routes both trees serve, relative to `/{workspace_id}`. None of
/// their extractors reads router state, so they take none: each tree applies
/// its own over them.
fn shared_routes() -> Router {
    Router::new()
        // The live feed reads Postgres only: publishers append to
        // `world_model_events` and every pod tails that table onto its own bus,
        // so any replica serves a subscriber.
        .route("/world-model/events", get(events::world_model_events_sse))
        .route(
            "/world-model/foot-traffic/current",
            post(foot_traffic::foot_traffic_current_batch),
        )
        .route(
            "/world-model/foot-traffic/radar",
            post(foot_traffic::foot_traffic_radar_batch),
        )
        .route(
            "/world-model/competitors",
            post(competitors::get_competitors),
        )
        // The UniFi camera list and the weather tiles and readings (`video`),
        // moved out of `oxy-app` on 2026-11-15, where both trees mounted them.
        // Each calls its vendor with the workspace's key and caches per pod.
        .route("/world-model/cameras", get(video::list_cameras))
        .route(
            "/world-model/weather/{layer}/{z}/{x}/{y}",
            get(video::weather_tile),
        )
        .route(
            "/world-model/weather/current",
            post(video::weather_current_batch),
        )
}

/// The workspace seam's share: merged inside `/api/{workspace_id}`.
///
/// The graph and cohort routes are the IDE's, so they ride this tree only — not
/// the external one, whose API-key auth and open CORS they were never under.
///
/// Concrete over its own state (domain S1), applied here: `oxy-server` builds
/// [`WorldModelState`] from `AppState` at the mount (`state_seams`).
pub fn workspace_routes(state: WorldModelState) -> Router {
    graph_routes().with_state(state).merge(shared_routes())
}

/// The IDE's World Model Graph and peer cohorts, over the state their
/// `ScanInputs` and SQL-port extractors read (`runtime_pool`).
fn graph_routes() -> Router<WorldModelState> {
    Router::new()
        // The World Model Graph. The handlers take `WorkspaceManagerReadOnly`
        // and resolve the model through `graph::source` (compile boundary
        // first), as the metric tree does, so any replica serves them.
        .route("/semantic/world-model", get(graph::get_world_model))
        .route(
            "/semantic/world-model/instances",
            get(graph::get_world_model_instances),
        )
        .route(
            "/semantic/world-model/filter-instances",
            get(graph::get_world_model_filter_instances),
        )
        .route(
            "/semantic/world-model/filter-counts",
            post(graph::post_world_model_filter_counts),
        )
        .route(
            "/semantic/world-model/instance-detail",
            get(graph::get_world_model_instance_detail),
        )
        .route(
            "/semantic/world-model/measure-breakdown",
            get(graph::get_world_model_measure_breakdown),
        )
        // Peer cohorts — the World Model instance panel's "compared to peers"
        // section. IDE twin of the customer-app mount in
        // `public_routes`; the two share `oxy_world_model::cohort`'s wire types and
        // differ only in how a caller gets in and whether the population is
        // reach-scoped. Not beside the metric-tree routes (`oxy-api-metric-monitoring`'s):
        // those are a sub-router so `metric_tree_probe` times exactly them, and a cohort
        // resolution's latency would pollute that signal.
        .route("/semantic/cohort", post(cohort::post_cohort))
}

/// The external seam's share: merged inside `/external/api/{workspace_id}`.
/// No route here reads router state, so it takes none.
pub fn external_routes() -> Router {
    shared_routes()
        // Thin LLM passthrough for the standalone voice assistant: takes an
        // Anthropic Messages payload (system + messages + optional tools),
        // resolves the workspace Anthropic key server-side, and returns the raw
        // content blocks — so the app never ships a provider key in the browser.
        .route(
            "/world-model/llm/messages",
            post(llm_proxy::proxy_llm_messages),
        )
}

/// The public seam's share, merged beside `oxy-app`'s public tree under `/api`,
/// outside the auth stack: the customer-app twins, where a bundle authenticates
/// inline at the customer-app gate (`crate::customer_app`), and the Toast
/// webhook, which authenticates the sender by HMAC (`crate::toast_webhook`).
///
/// Concrete over its own state (domain S1), applied here, as
/// [`workspace_routes`] is.
pub fn public_routes(state: WorldModelState) -> Router {
    Router::new()
        // Toast's `order_updated` deliveries, published onto the live feed. Out
        // of `oxy-app`'s `build_public_routes` on 2026-11-15.
        .route(
            "/webhooks/toast/orders",
            post(toast_webhook::toast_order_webhook),
        )
        .route(
            "/projects/{project_id}/semantic/world-model",
            get(customer_app::world_model::get_world_model),
        )
        .route(
            "/projects/{project_id}/semantic/world-model/instances",
            get(customer_app::world_model::get_world_model_instances),
        )
        .route(
            "/projects/{project_id}/semantic/world-model/measure-breakdown",
            get(customer_app::world_model::get_measure_breakdown),
        )
        // Peer cohorts. Scoped to the caller's reach, so unlike the
        // population-wide IDE twin it refuses rather than answers when the
        // entity is not bound to the locations registry.
        .route(
            "/projects/{project_id}/semantic/cohort",
            post(customer_app::cohort::post_cohort),
        )
        .with_state(state)
}

/// Pod placement for [`public_routes`], relative to `/api`. The four twins
/// read the compile boundary and Postgres only: a custom app must not go down
/// with the Factory. The Toast webhook resolves the workspace's config through
/// the compile boundary first (#2816) and appends to `world_model_events`.
pub fn public_route_roles() -> &'static [RouteRoleDecl] {
    &[
        // As `oxy-app`'s `route_fleet` declared it: method `*`, FleetOk.
        RouteRoleDecl {
            method: "*",
            path: "/webhooks/toast/orders",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/projects/{project_id}/semantic/world-model",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/projects/{project_id}/semantic/world-model/instances",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/projects/{project_id}/semantic/world-model/measure-breakdown",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/projects/{project_id}/semantic/cohort",
            role: RouteRole::FleetOk,
        },
    ]
}

/// Pod placement for [`workspace_routes`], relative to the workspace tree.
/// The external tree carries no declarations (its curated router drops them);
/// every route there falls to the FleetOk default, which is the truth here.
pub fn workspace_route_roles() -> &'static [RouteRoleDecl] {
    &[
        RouteRoleDecl {
            method: "GET",
            path: "/world-model/events",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/world-model/foot-traffic/current",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/world-model/foot-traffic/radar",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/world-model/competitors",
            role: RouteRole::FleetOk,
        },
        // The camera list and the weather (`video`), as `oxy-app`'s
        // `route_fleet` declared them: method `*`, FleetOk. UniFi and
        // OpenWeatherMap over HTTP; no disk.
        RouteRoleDecl {
            method: "*",
            path: "/world-model/cameras",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "*",
            path: "/world-model/weather/{layer}/{z}/{x}/{y}",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "*",
            path: "/world-model/weather/current",
            role: RouteRole::FleetOk,
        },
        // The graph and cohort routes: the scan root resolves through the
        // compile boundary first, working copy second, and warehouse execution
        // needs only config + secrets. No `.git`, no state dir, and the branch
        // a request reads is pinned by `workspace_middleware`, not here.
        RouteRoleDecl {
            method: "GET",
            path: "/semantic/world-model",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/semantic/world-model/instances",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/semantic/world-model/filter-instances",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/semantic/world-model/filter-counts",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/semantic/world-model/instance-detail",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/semantic/world-model/measure-breakdown",
            role: RouteRole::FleetOk,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/semantic/cohort",
            role: RouteRole::FleetOk,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The surface state over the real workspace ports, copied out of a bare
    /// router state through its sub-states, as `oxy-server`'s mount copies it.
    fn test_state() -> WorldModelState {
        use axum::extract::FromRef;
        use oxy_app_core::sub_states::{RuntimePorts, SemanticCaches, ServeProfile};
        use oxy_workspace_runtime::runtime_host::{RuntimeHost, RuntimeHostParts};
        let state =
            oxy_app_core::app_state::bare_app_state(oxy_app_core::app_state::BareAppStateParts {
                authz: oxy_server_authz::enforcer(),
                compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(),
                compile_dispatcher: crate::no_compiles::factory(),
                monitoring: crate::no_monitoring::adapters(),
                compiled_revisions: oxy_app_core::app_state::compiled_revisions(),
                workspace_opener: crate::workspace_ports::workspace_opener(),
                local_duckdb: crate::workspace_ports::local_duckdb(),
                feature_flags: crate::workspace_ports::feature_flags(),
                metric_usage: crate::workspace_ports::metric_usage(),
                tenancy: crate::workspace_ports::tenancy_membership(),
                platform_db: crate::workspace_ports::platform_db(),
            });
        let ports = RuntimePorts::from_ref(&state);
        WorldModelState {
            sql: crate::workspace_sql::WorkspaceSqlAdapter::port(ports.local_duckdb),
            executors: crate::workspace_metric_executors::WorkspaceMetricExecutorsAdapter::port(
                ports.compile_host.clone(),
                ports.local_duckdb,
            ),
            boundaries: crate::world_model_boundaries::CustomAppBoundariesAdapter::port(
                RuntimeHost::new(RuntimeHostParts {
                    compile: ports.compile_host.clone(),
                    dispatcher: ports.compile_dispatcher.clone(),
                    monitoring: ports.monitoring.clone(),
                    revisions: ports.compiled_revisions.clone(),
                    pool_ceiling: oxy_app_core::config::BootConfig::current()
                        .airhouse_pool
                        .ceiling(),
                    workspace_opener: ports.workspace_opener.clone(),
                    local_duckdb: ports.local_duckdb,
                    feature_flags: ports.feature_flags,
                    metric_usage: ports.metric_usage,
                }),
            ),
            caches: SemanticCaches::from_ref(&state),
            tenancy: state.tenancy.clone(),
            profile: ServeProfile::from_ref(&state),
            revisions: ports.compiled_revisions.clone(),
        }
    }

    /// The graph and cohort routes came from `oxy-app`, where `route_fleet`'s
    /// type proved the role. Here the role is a declaration, so hold it: each
    /// is DECLARED FleetOk — not merely unclassified, which also reads FleetOk
    /// and is what a dropped row would look like. A read pinned to the
    /// singleton would stop the World Model panel whenever the ide restarts.
    /// That no handler here reaches for the working copy is held by
    /// `graph::source`'s `nothing_here_reads_the_working_copy_directly` and
    /// `oxy-app`'s `undeclared_mounts_stay_diskless`.
    #[test]
    fn the_graph_and_cohort_routes_are_declared_fleet_ok() {
        let declared = workspace_route_roles();
        for (method, path) in [
            ("GET", "/semantic/world-model"),
            ("GET", "/semantic/world-model/instances"),
            ("GET", "/semantic/world-model/filter-instances"),
            ("POST", "/semantic/world-model/filter-counts"),
            ("GET", "/semantic/world-model/instance-detail"),
            ("GET", "/semantic/world-model/measure-breakdown"),
            ("POST", "/semantic/cohort"),
        ] {
            let found: Vec<_> = declared
                .iter()
                .filter(|d| d.method == method && d.path == path)
                .collect();
            assert_eq!(
                found.len(),
                1,
                "{method} {path}: declared {} times",
                found.len()
            );
            assert_eq!(found[0].role, RouteRole::FleetOk, "{method} {path}");
        }
    }
    /// The camera list and the weather came from `oxy-app`, where `route_fleet`
    /// declared them `*` FleetOk on the workspace tree. Here the role is a
    /// declaration, so hold it: each is declared exactly once, FleetOk, and
    /// the classifier matches a live URI against it rather than the default.
    /// (These replace the `/world-model/cameras` rows `oxy-app`'s
    /// `role_manifest_tests` held, which would now pass on the default.)
    #[test]
    fn the_camera_and_weather_routes_are_declared_fleet_ok() {
        use oxy_app_core::pods::role_manifest::declared_role_in;
        let declared = workspace_route_roles();
        for path in [
            "/world-model/cameras",
            "/world-model/weather/{layer}/{z}/{x}/{y}",
            "/world-model/weather/current",
        ] {
            let found: Vec<_> = declared.iter().filter(|d| d.path == path).collect();
            assert_eq!(found.len(), 1, "{path}: declared {} times", found.len());
            assert_eq!(found[0].method, "*", "{path}");
            assert_eq!(found[0].role, RouteRole::FleetOk, "{path}");
        }
        let decls: Vec<_> = declared
            .iter()
            .map(|d| (d.method, format!("/api/{{workspace_id}}{}", d.path), d.role))
            .collect();
        for (method, uri) in [
            ("GET", "/api/d9830be4-c6a4/world-model/cameras"),
            (
                "GET",
                "/api/d9830be4-c6a4/world-model/weather/precipitation_new/3/4/5",
            ),
            ("POST", "/api/d9830be4-c6a4/world-model/weather/current"),
        ] {
            assert_eq!(
                declared_role_in(&decls, method, uri),
                Some(RouteRole::FleetOk),
                "{method} {uri} must match a FleetOk declaration"
            );
        }
    }

    /// The Toast webhook came from `oxy-app`'s public tree, where `route_fleet`
    /// declared it `*` FleetOk. Hold the method as well as the role, and that
    /// the classifier matches the live URI against it rather than the default.
    #[test]
    fn the_toast_webhook_is_declared_fleet_ok() {
        use oxy_app_core::pods::role_manifest::declared_role_in;
        let declared = public_route_roles();
        let found: Vec<_> = declared
            .iter()
            .filter(|d| d.path == "/webhooks/toast/orders")
            .collect();
        assert_eq!(found.len(), 1, "declared {} times", found.len());
        assert_eq!(found[0].method, "*");
        assert_eq!(found[0].role, RouteRole::FleetOk);
        let decls: Vec<_> = declared
            .iter()
            .map(|d| (d.method, format!("/api{}", d.path), d.role))
            .collect();
        assert_eq!(
            declared_role_in(&decls, "POST", "/api/webhooks/toast/orders"),
            Some(RouteRole::FleetOk)
        );
    }

    /// Both trees mount the camera list and the weather. TRACE, which none of
    /// them takes, answers 405 from a mounted path and 404 from an unmounted
    /// one, without calling a vendor.
    #[tokio::test]
    async fn both_trees_mount_the_camera_and_weather_routes() {
        use axum::body::Body;
        use axum::http::{Method, Request, StatusCode};
        use tower::ServiceExt;

        for (tree, router) in [
            ("workspace", workspace_routes(test_state())),
            ("external", external_routes()),
        ] {
            for uri in [
                "/world-model/cameras",
                "/world-model/weather/precipitation_new/3/4/5",
                "/world-model/weather/current",
                "/world-model/nothing-mounts-this",
            ] {
                let status = router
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
                let want = if uri.ends_with("nothing-mounts-this") {
                    StatusCode::NOT_FOUND
                } else {
                    StatusCode::METHOD_NOT_ALLOWED
                };
                assert_eq!(status, want, "{tree} tree: {uri}");
            }
        }
    }

    /// The customer-app twins and the Toast webhook came from `oxy-app`'s
    /// public tree, where `route_fleet` declared them; here the declaration is
    /// a list, so hold it. Each is declared FleetOk exactly once — not merely
    /// unclassified, which also reads FleetOk and is what a dropped row would
    /// look like.
    #[test]
    fn the_public_routes_are_declared_fleet_ok_exactly_once() {
        let declared = public_route_roles();
        assert_eq!(declared.len(), 5);
        for decl in declared {
            let same = declared
                .iter()
                .filter(|d| d.method == decl.method && d.path == decl.path)
                .count();
            assert_eq!(
                same, 1,
                "{} {}: declared {same} times",
                decl.method, decl.path
            );
            assert_eq!(
                decl.role,
                RouteRole::FleetOk,
                "{} {}",
                decl.method,
                decl.path
            );
        }
    }

    /// A declaration with no route behind it (or a route moved without its
    /// declaration) leaves the two lists disagreeing. TRACE, which no route
    /// here takes, answers 405 from a mounted path and 404 from an unmounted
    /// one, without running a handler.
    #[tokio::test]
    async fn every_declared_twin_is_mounted() {
        use axum::body::Body;
        use axum::http::{Method, Request, StatusCode};
        use tower::ServiceExt;

        let router = public_routes(test_state());
        for decl in public_route_roles() {
            let uri = decl
                .path
                .replace("{project_id}", "00000000-0000-0000-0000-000000000001");
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::TRACE)
                        .uri(&uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "{} is declared but not mounted",
                decl.path
            );
        }
    }
}

/// The live feed's process-lifetime jobs, started by `serve`'s boot on every
/// serve process (not singleton-gated: each pod fills its own buses).
///
/// One seam rather than three because they are one feature: without the tailer
/// a webhook that lands on another replica reaches nobody here, and without the
/// bridge no camera event is published at all.
pub fn background() -> Vec<BackgroundSeam> {
    vec![BackgroundSeam {
        name: "world_model_live_feed",
        start: |deps| {
            // Bridge camera domain events (compliance ingest, health
            // transitions) onto the feed, appending through the boot's
            // platform database.
            let db = deps.db.clone();
            oxy_cameras::service::events::set_sink(Box::new(move |workspace_id, event| {
                camera_bridge::publish_camera_domain_event(&db, workspace_id, event)
            }));
            // Publishers append to `world_model_events`; the tailer turns those
            // rows back into SSE frames on THIS pod, so it runs everywhere, the
            // publishing pod included. The reaper trims the retained window.
            events::spawn_world_model_tailer();
            events::spawn_world_model_reaper();
            None
        },
    }]
}

#[cfg(test)]
#[path = "../../test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[cfg(test)]
#[path = "../../test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[cfg(test)]
#[path = "../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;

// The adapters below name this crate by its external name, as `oxy-server`
// does; inside the crate's own tests that name must resolve to `crate`.
#[cfg(test)]
extern crate self as oxy_api_world_model;
#[cfg(test)]
#[path = "../../server/src/workspace_metric_executors.rs"]
// The real metric-executor port (domain S3-2), as `oxy-server` wires it.
mod workspace_metric_executors;
#[cfg(test)]
#[path = "../../server/src/workspace_sql.rs"]
// The real workspace SQL port (domain S3-1), as `oxy-server` wires it.
mod workspace_sql;
#[cfg(test)]
#[path = "../../server/src/surface_contexts/world_model.rs"]
// The real custom-app boundary port (domain S3-3), as `oxy-server` wires it.
mod world_model_boundaries;
