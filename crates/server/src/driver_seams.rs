//! The surfaces whose routes need the driver ports (depth agentic-4, B2).
//!
//! `SurfaceSeams` (`oxy-surface-core`) carries routers the composition builds in
//! `main`, before any `AgenticState` exists, so it cannot carry the driver
//! ports (`agentic_runtime::drivers::AgenticDrivers`), which are built from
//! that state. So a surface whose handlers start or read agentic runs
//! hands this root a **builder** instead: `fn(&AgenticDrivers) -> Router`, here,
//! and the router assembly (`router::entry`) calls it once the drivers exist,
//! merging the result into the same seam the router used to arrive on. Path,
//! middleware order and the route's pod declaration (`route_roles()`, still in
//! `SurfaceSeams`) are unchanged: only when the router is built moves.
//!
//! A builder takes the drivers by reference and hands each handler the port it
//! needs by value, in a closure (`ask::ask_with`): never an `Extension`, so a
//! route mounted without the port does not compile.
//!
//! A builder also takes the router state (domain S1): a surface whose router
//! is concrete over its own state (`oxy-api-documents`) is handed that state
//! here, built from `AppState` at the mount, and returns a router with it
//! applied. The builders of surfaces still over `AppState` ignore it.

use agentic_runtime::drivers::AgenticDrivers;
use axum::extract::FromRef;

use crate::router::AppState;

/// A surface's router, built over the driver ports and the router state.
pub type DriverRoutes = fn(&AgenticDrivers, &AppState) -> axum::Router;

/// The builders, by the seam their router merges into.
pub struct DriverSeams {
    /// Merged with `SurfaceSeams::api`, at the protected-tree root.
    pub api: &'static [DriverRoutes],
    /// Merged with `SurfaceSeams::workspace`, inside `/{workspace_id}`, before
    /// the workspace middleware (depth agentic-4 B4).
    pub workspace: &'static [DriverRoutes],
    /// Merged with `SurfaceSeams::previews`, beside the workspace tree.
    pub previews: &'static [DriverRoutes],
    /// Merged with `SurfaceSeams::public`, beside the public tree.
    pub public: &'static [DriverRoutes],
}

/// The surfaces that need the drivers. A surface joins here, not in
/// `surface_seams()`, in the PR that moves it onto the ports.
pub const DRIVER_SEAMS: DriverSeams = DriverSeams {
    // `/documents/ask` answers through `AnalyticsRuns::headless`.
    api: &[documents_routes],
    // Slack's webhooks start agent runs; the custom-app agent piece's
    // one-shot ask (`/projects/{project_id}/agents/{agent_id}/asks`) starts
    // one (depth agentic-4 B3; `oxy-api-custom-apps-agent` since domain CA3).
    // Their roles stay in `SurfaceSeams::public`.
    public: &[slack_public_routes, custom_apps_agent_routes],
    // Airway's lease reads and releases (`AirwayRuns`), and a schedule's
    // run-now and backfill (`ScheduleFire`) (depth agentic-4 B4). Their roles
    // stay in `SurfaceSeams::workspace`.
    // ...and the previews' staging compile routes, over the same state as
    // their `/previews` routes, which plan an Airway sample at submit
    // (`AirwayRuns::plan_sample`, PV-C; state seams before). Their roles stay
    // in `SurfaceSeams::{workspace, previews}`.
    workspace: &[
        airway_routes,
        automations_workspace_routes,
        previews_workspace_routes,
    ],
    previews: &[previews_routes],
};

/// `oxy-api-documents`' router, over its own state (domain S1): the pieces
/// its handlers take — the runtime ports and the platform database port its
/// guards and `org_middleware` read through — copied out of `state` here, and
/// applied inside the surface. Lifted into `AppState`'s tree with the unit
/// state, which the already-applied router ignores.
fn documents_routes(drivers: &AgenticDrivers, state: &AppState) -> axum::Router {
    oxy_api_documents::routes(
        drivers,
        oxy_api_documents::DocumentsState {
            workspaces: crate::surface_contexts::documents::DocumentWorkspacesAdapter::port(state),
            platform: state.platform_db.clone(),
        },
    )
    .with_state(())
}

/// `oxy-api-custom-apps-agent`'s router (domain CA3), over its own state
/// ([`custom_apps_agent_state`]), applied inside the surface and lifted into
/// `AppState`'s tree with the unit state.
/// Public so a sibling surface's tests build the tree as served from this one
/// door (`oxy-api-custom-apps`' flat test router): they may take `oxy-server`
/// as a dev-dependency, never the agent piece itself.
pub fn custom_apps_agent_routes(drivers: &AgenticDrivers, state: &AppState) -> axum::Router {
    oxy_api_custom_apps_agent::routes(drivers, custom_apps_agent_state(state)).with_state(())
}

/// `oxy-api-custom-apps-agent`'s state (domain S1), copied out of `state`: the
/// host ports, the semantic caches, the agentic state and the tenancy
/// membership port its handlers read, and the `app.staging.held` writer
/// (`oxy_api_custom_apps_functions::staging_held`), the port by which a held ask or
/// automation run is recorded without the piece naming its sibling, and the
/// preview queue a preview-mode automation run is registered on. The one
/// place it is built; public so the integration tests that drive the handlers
/// directly build it the same way.
pub fn custom_apps_agent_state(
    state: &AppState,
) -> oxy_api_custom_apps_agent::CustomAppsAgentState {
    oxy_api_custom_apps_agent::CustomAppsAgentState {
        workspaces: crate::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(
            crate::surface_contexts::host_of(state),
        ),
        executors: crate::workspace_metric_executors::WorkspaceMetricExecutorsAdapter::port(
            state.compile_host.clone(),
            state.local_duckdb,
        ),
        caches: oxy_surface_core::sub_states::SemanticCaches::from_ref(state),
        agentic: state.agentic_state.clone(),
        tenancy: state.tenancy.clone(),
        held: oxy_api_custom_apps_functions::staging_held::held_log(),
        run_queue: crate::runtime_host::run_queue(),
        preview_runs:
            crate::surface_contexts::custom_apps_agent_preview_runs::EnvironmentPreviewRunsAdapter::port(
                crate::runtime_host::run_queue(),
            ),
    }
}

/// `oxy-api-slack`'s public router, over its own state (domain S1): the
/// semantic caches and runtime ports its two webhooks build an agent run's
/// host from, copied out of `state` here and applied inside the surface.
fn slack_public_routes(drivers: &AgenticDrivers, state: &AppState) -> axum::Router {
    oxy_api_slack::public_routes(
        drivers,
        oxy_api_slack::SlackWebhookState {
            caches: oxy_surface_core::sub_states::SemanticCaches::from_ref(state),
            contexts: crate::surface_contexts::slack::SlackContextsAdapter::port(
                crate::surface_contexts::host_of(state),
            ),
            revisions: state.compiled_revisions.clone(),
            opener: crate::workspace_ports::workspace_opener(),
        },
    )
    .with_state(())
}

/// `oxy-api-airway`'s and `oxy-api-automations`' routers, each over its own
/// state (domain S1): the platform database port their role guards read
/// through, copied out of `state` here and applied inside the surface. Lifted
/// into `AppState`'s tree with the unit state, as `documents_routes` is.
fn airway_routes(drivers: &AgenticDrivers, state: &AppState) -> axum::Router {
    oxy_api_airway::routes(drivers, state.platform_db.clone()).with_state(())
}

fn automations_workspace_routes(drivers: &AgenticDrivers, state: &AppState) -> axum::Router {
    oxy_api_automations::workspace_routes(drivers, state.platform_db.clone()).with_state(())
}

/// `oxy-api-previews`' state: the compile ports, the platform database port
/// its role guards read through, the runtime's `RunQueue` adapter its
/// preview-run writes go through (domain R7), and the airway driver port a
/// sample is planned through.
fn previews_state(drivers: &AgenticDrivers, state: &AppState) -> oxy_api_previews::PreviewsState {
    oxy_api_previews::PreviewsState {
        compile_host: oxy_compile::CompileHost::from_ref(state),
        platform: oxy_access::PlatformDatabase::from_ref(state),
        run_queue: crate::runtime_host::run_queue(),
        airway: drivers.airway.clone(),
    }
}

fn previews_routes(drivers: &AgenticDrivers, state: &AppState) -> axum::Router {
    oxy_api_previews::routes(previews_state(drivers, state)).with_state(())
}

fn previews_workspace_routes(drivers: &AgenticDrivers, state: &AppState) -> axum::Router {
    oxy_api_previews::workspace_routes(previews_state(drivers, state)).with_state(())
}

/// [`DRIVER_SEAMS`]' routers, built; also the seams' own routers they join.
pub struct DriverRouters {
    pub api: axum::Router,
    pub workspace: axum::Router,
    pub previews: axum::Router,
    pub public: axum::Router,
}

impl DriverSeams {
    /// Every builder, over `drivers` and `state`, merged per seam.
    pub fn build(&self, drivers: &AgenticDrivers, state: &AppState) -> DriverRouters {
        let merged = |builders: &[DriverRoutes]| {
            builders.iter().fold(axum::Router::new(), |router, build| {
                router.merge(build(drivers, state))
            })
        };
        DriverRouters {
            api: merged(self.api),
            workspace: merged(self.workspace),
            previews: merged(self.previews),
            public: merged(self.public),
        }
    }
}
