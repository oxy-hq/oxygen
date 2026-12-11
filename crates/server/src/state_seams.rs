//! The surfaces whose routers are built from the router state (domain S1).
//!
//! `SurfaceSeams` (`oxy-surface-core`) carries routers the composition builds in
//! `main`, before any `AppState` exists. A surface whose router is concrete
//! over its own state (`routes(state: <Surface>State) -> Router`) cannot be
//! built there without a second, stateless copy of the ports it takes
//! (`reconcile::enqueue::compile_host()`, `workspace_ports::platform_db()`),
//! which could drift from what `AppState` carries. So such a surface hands
//! this root a **builder** instead, `fn(&AppState) -> Router`, and
//! the router assembly (`router::entry`) calls it once `AppState` exists,
//! merging the result into the seam the router used to arrive on, before the
//! seam's layers are applied. Path, middleware order and the route's pod
//! declaration (still in `SurfaceSeams`) are unchanged: only when the router
//! is built moves.
//!
//! One source: a builder copies its surface state out of `AppState`'s own
//! fields, through the `FromRef` sub-states where one fits, and returns the
//! router with it applied, lifted into `AppState`'s tree with the unit state
//! (which the applied router ignores). A surface that also needs the driver
//! ports is a driver seam (`crate::driver_seams`), whose builders take the
//! state too.

use axum::extract::FromRef;
use oxy_access::PlatformDatabase;
use oxy_compile::CompileHost;
use oxy_observability::ObservabilityHandle;
use oxy_surface_core::seams::{AdminNest, AdminSection};
use oxy_surface_core::sub_states::{SemanticCaches, ServeProfile};

use crate::router::AppState;

/// A surface's router, built over the router state.
pub type StateRoutes = fn(&AppState) -> axum::Router;

/// A surface's staff-console nests, built over the router state.
pub type StateNests = fn(&AppState) -> Vec<AdminNest>;

/// A surface's staff-console sections, built over the router state.
pub type StateSections = fn(&AppState) -> Vec<AdminSection>;

/// The builders, by the seam their router merges into.
pub struct StateSeams {
    /// Merged with `SurfaceSeams::api`, at the protected-tree root.
    pub api: &'static [StateRoutes],
    /// Merged with `SurfaceSeams::workspace`, inside `/{workspace_id}`, before
    /// the workspace middleware.
    pub workspace: &'static [StateRoutes],
    /// Merged with `SurfaceSeams::previews`, beside the workspace tree.
    pub previews: &'static [StateRoutes],
    /// Merged with `SurfaceSeams::public`, beside the public tree.
    pub public: &'static [StateRoutes],
    /// Merged with `SurfaceSeams::external`, the curated
    /// `/external/api/{workspace_id}` tree.
    pub external: &'static [StateRoutes],
    /// Appended to `SurfaceSeams::admin`, after the seam's own. Each section
    /// takes its own capability layer, so its place in the list is free.
    pub admin: &'static [StateSections],
    /// Appended to `SurfaceSeams::admin_nests`, after the seam's own.
    pub admin_nests: &'static [StateNests],
}

/// The surfaces built over the state. A surface joins here, not in
/// `surface_seams()`, in the PR that makes its router concrete over its own
/// state.
pub const STATE_SEAMS: StateSeams = StateSeams {
    // Tenancy's onboarding (a GitHub import queues a compile) and the
    // notifications inbox (a function action reads the preagg cache).
    // ...and the custom-app console, lists and home (`custom_apps_seams`).
    api: &[
        tenancy_onboarding_routes,
        notifications_routes,
        crate::custom_apps_seams::custom_apps_api_routes,
    ],
    workspace: &[
        // The World Model Graph and peer cohorts, with the live feed, foot
        // traffic, competitors, cameras and weather.
        world_model_workspace_routes,
        // The semantic explorer, the SQL execute, the revision reads and the
        // pre-aggregation status and rebuild.
        semantic_workspace_routes,
        metric_monitoring_workspace_routes,
        previews_workspace_routes,
        eval_workspace_routes,
        observability_workspace_routes,
        tenancy_onboarding_workspace_routes,
        workspace_config_workspace_routes,
        workspaces_workspace_routes,
        // The workspace's custom apps and their secrets.
        crate::custom_apps_seams::custom_apps_workspace_routes,
    ],
    previews: &[previews_routes],
    // The GitHub App's webhook receiver hands a verified push to the
    // `CompileHost`.
    // ...and signing in, whose `/auth/config` reports how this process was
    // started; and the world model's customer-app twins and the Toast order
    // webhook.
    public: &[
        github_public_routes,
        identity_public_routes,
        world_model_public_routes,
        // The custom-app public tree: health, logs, webhooks, the shell and
        // events.
        crate::custom_apps_seams::custom_apps_public_routes,
    ],
    // The anomaly inbox, and the SQL execute and the semantic compile and
    // execute, for standalone apps.
    external: &[metric_monitoring_external_routes, semantic_external_routes],
    // Admin → Observability, over the product store.
    // ...and the custom-app CI publish tokens.
    admin: &[
        observability_admin_sections,
        crate::custom_apps_seams::custom_apps_admin_sections,
    ],
    // The compile console (`/admin/compiles`), after `oxy-api-admin`'s task
    // fleet console, the order `oxy-app` nested them in.
    admin_nests: &[previews_admin_nests],
};

/// `oxy-api-metric-monitoring`'s state: the metric-executor port over the
/// compile ports and the DuckDB pool, from `AppState`, and the runtime's `RunQueue` adapter
/// a manual scan queues its Insights delivery through (domain R2), which only
/// this root names.
fn metric_monitoring_state(state: &AppState) -> oxy_api_metric_monitoring::MetricMonitoringState {
    oxy_api_metric_monitoring::MetricMonitoringState {
        executors: crate::workspace_metric_executors::WorkspaceMetricExecutorsAdapter::port(
            CompileHost::from_ref(state),
            state.local_duckdb,
        ),
        run_queue: crate::runtime_host::run_queue(),
    }
}

fn metric_monitoring_workspace_routes(state: &AppState) -> axum::Router {
    oxy_api_metric_monitoring::workspace_routes(metric_monitoring_state(state)).with_state(())
}

fn metric_monitoring_external_routes(state: &AppState) -> axum::Router {
    oxy_api_metric_monitoring::external_routes(metric_monitoring_state(state)).with_state(())
}

/// `oxy-api-previews`' state: the compile ports, the platform database port
/// its role guards read through, and the runtime's `RunQueue` adapter its
/// preview-run writes go through (domain R7).
fn previews_state(state: &AppState) -> oxy_api_previews::PreviewsState {
    oxy_api_previews::PreviewsState {
        compile_host: CompileHost::from_ref(state),
        platform: PlatformDatabase::from_ref(state),
        run_queue: crate::runtime_host::run_queue(),
    }
}

fn previews_routes(state: &AppState) -> axum::Router {
    oxy_api_previews::routes(previews_state(state)).with_state(())
}

fn previews_workspace_routes(state: &AppState) -> axum::Router {
    oxy_api_previews::workspace_routes(previews_state(state)).with_state(())
}

fn previews_admin_nests(state: &AppState) -> Vec<AdminNest> {
    oxy_api_previews::admin_nests(
        CompileHost::from_ref(state),
        crate::runtime_host::run_queue(),
    )
}

fn eval_workspace_routes(state: &AppState) -> axum::Router {
    oxy_api_eval::workspace_routes(
        CompileHost::from_ref(state),
        crate::runtime_host::task_queue(),
    )
    .with_state(())
}

/// `oxy-api-semantic`'s state: the ports its executes, scans and rollup
/// reads go through (domain S3-3), and the agentic state a pre-aggregation
/// rebuild enqueues through (`None` on the internal router, where the rebuild
/// answers 503).
fn semantic_state(state: &AppState) -> oxy_api_semantic::SemanticState {
    oxy_api_semantic::SemanticState {
        ports: oxy_api_semantic::ports::SemanticPorts {
            sql: crate::workspace_sql::WorkspaceSqlAdapter::port(state.local_duckdb),
            executors: crate::workspace_metric_executors::WorkspaceMetricExecutorsAdapter::port(
                CompileHost::from_ref(state),
                state.local_duckdb,
            ),
            runtime: crate::surface_contexts::semantic::SemanticRuntimeAdapter::port(
                crate::surface_contexts::host_of(state),
            ),
        },
        agentic: state.agentic_state.clone(),
    }
}

fn semantic_workspace_routes(state: &AppState) -> axum::Router {
    oxy_api_semantic::workspace_routes(semantic_state(state)).with_state(())
}

fn semantic_external_routes(state: &AppState) -> axum::Router {
    oxy_api_semantic::external_routes(semantic_state(state)).with_state(())
}

fn github_public_routes(state: &AppState) -> axum::Router {
    oxy_api_github::public_routes(CompileHost::from_ref(state)).with_state(())
}

/// `oxy-api-world-model`'s state: the ports its warehouse, scans and
/// customer-app gate and boundary go through (domain S3-3; the boundary's
/// adapter holds the tenancy membership port the viewer's reach asks), the
/// preagg cache, and the serve profile.
fn world_model_state(state: &AppState) -> oxy_api_world_model::WorldModelState {
    oxy_api_world_model::WorldModelState {
        sql: crate::workspace_sql::WorkspaceSqlAdapter::port(state.local_duckdb),
        executors: crate::workspace_metric_executors::WorkspaceMetricExecutorsAdapter::port(
            CompileHost::from_ref(state),
            state.local_duckdb,
        ),
        boundaries: crate::surface_contexts::world_model::CustomAppBoundariesAdapter::port(
            crate::surface_contexts::host_of(state),
            state.tenancy.clone(),
        ),
        caches: oxy_surface_core::sub_states::SemanticCaches::from_ref(state),
        revisions: state.compiled_revisions.clone(),
        // Read-only by pod (domain S7-3a-2): the world-model routes serve on
        // fleet replicas (the Toast webhook is FleetOk), so the state holds an
        // opener with no working-copy method at all.
        opener: crate::workspace_ports::read_only_workspace_opener(),
    }
}

fn world_model_workspace_routes(state: &AppState) -> axum::Router {
    oxy_api_world_model::workspace_routes(world_model_state(state)).with_state(())
}

fn world_model_public_routes(state: &AppState) -> axum::Router {
    oxy_api_world_model::public_routes(world_model_state(state)).with_state(())
}

/// `oxy-api-observability`'s state: the product observability store's handle
/// (the tenant Traces console's ClickHouse, not platform telemetry), which
/// resolves the store per call, so a store the boot retry registers later is
/// still seen.
fn observability_state(state: &AppState) -> oxy_api_observability::ObservabilityState {
    oxy_api_observability::ObservabilityState {
        observability: ObservabilityHandle::new(state.observability.clone()),
    }
}

fn observability_workspace_routes(state: &AppState) -> axum::Router {
    oxy_api_observability::workspace_routes(observability_state(state)).with_state(())
}

fn observability_admin_sections(state: &AppState) -> Vec<AdminSection> {
    oxy_api_observability::admin_sections(observability_state(state))
}

/// The seam routers [`StateSeams::merged_into`] adds to: the ones
/// `SurfaceSeams` carried in.
pub struct SeamRouters {
    pub api: axum::Router,
    pub workspace: axum::Router,
    pub previews: axum::Router,
    pub public: axum::Router,
    pub external: axum::Router,
    pub admin: Vec<AdminSection>,
    pub admin_nests: Vec<AdminNest>,
}

/// [`SeamRouters`] lifted into `AppState`'s tree: every seam router arrives
/// applied (`Router<()>`, domain S1-6a), and the router assembly lifts them
/// here, once, before it layers or nests any of them.
pub struct LiftedSeamRouters {
    pub api: axum::Router<AppState>,
    pub workspace: axum::Router<AppState>,
    pub previews: axum::Router<AppState>,
    pub public: axum::Router<AppState>,
    pub external: axum::Router<AppState>,
    pub admin: Vec<AdminSection>,
    pub admin_nests: Vec<AdminNest>,
}

impl SeamRouters {
    /// Each router lifted with `.with_state(())`.
    pub fn lifted(self) -> LiftedSeamRouters {
        LiftedSeamRouters {
            api: self.api.with_state(()),
            workspace: self.workspace.with_state(()),
            previews: self.previews.with_state(()),
            public: self.public.with_state(()),
            external: self.external.with_state(()),
            admin: self.admin,
            admin_nests: self.admin_nests,
        }
    }
}

impl StateSeams {
    /// [`Self::merged_into`], [`SeamRouters::lifted`] into `AppState`'s tree:
    /// what the router assembly mounts.
    pub fn lifted_into(&self, state: &AppState, seams: SeamRouters) -> LiftedSeamRouters {
        self.merged_into(state, seams).lifted()
    }

    /// Every builder, over `state`, merged into the seam routers it rides.
    /// Called by the router assembly before any of them is layered or nested,
    /// so the built routes inherit exactly what the seam's own routes do.
    pub fn merged_into(&self, state: &AppState, seams: SeamRouters) -> SeamRouters {
        let merged = |router: axum::Router, builders: &[StateRoutes]| {
            builders
                .iter()
                .fold(router, |router, build| router.merge(build(state)))
        };
        let mut admin = seams.admin;
        admin.extend(self.admin.iter().flat_map(|build| build(state)));
        let mut admin_nests = seams.admin_nests;
        admin_nests.extend(self.admin_nests.iter().flat_map(|build| build(state)));
        SeamRouters {
            api: merged(seams.api, self.api),
            workspace: merged(seams.workspace, self.workspace),
            previews: merged(seams.previews, self.previews),
            public: merged(seams.public, self.public),
            external: merged(seams.external, self.external),
            admin,
            admin_nests,
        }
    }
}

/// `seams` with [`STATE_SEAMS`]' routers merged in over `state`, as the router
/// assembly merges them at boot: what a test that inspects the composed seams
/// directly, rather than through the served router, reads.
#[cfg(test)]
pub(crate) fn with_state_routes(
    mut seams: oxy_surface_core::seams::SurfaceSeams,
    state: &AppState,
) -> oxy_surface_core::seams::SurfaceSeams {
    let take = |router: &mut axum::Router| std::mem::replace(router, axum::Router::new());
    let built = STATE_SEAMS.merged_into(
        state,
        SeamRouters {
            api: take(&mut seams.api.routes),
            workspace: take(&mut seams.workspace.routes),
            previews: take(&mut seams.previews.routes),
            public: take(&mut seams.public.routes),
            external: take(&mut seams.external),
            admin: std::mem::take(&mut seams.admin),
            admin_nests: std::mem::take(&mut seams.admin_nests),
        },
    );
    seams.api.routes = built.api;
    seams.workspace.routes = built.workspace;
    seams.previews.routes = built.previews;
    seams.public.routes = built.public;
    seams.external = built.external;
    seams.admin = built.admin;
    seams.admin_nests = built.admin_nests;
    seams
}

/// `oxy-api-tenancy`'s onboarding state: the compile ports a GitHub import
/// queues through, the platform database port its guards and `org_middleware`
/// read through, and the `PlatformNotices` port the workspace-ready notice
/// goes through.
fn onboarding_state(state: &AppState) -> oxy_api_tenancy::onboarding::OnboardingState {
    oxy_api_tenancy::onboarding::OnboardingState {
        compile_host: CompileHost::from_ref(state),
        platform: PlatformDatabase::from_ref(state),
        notices: crate::notifications_ports::platform_notices(),
    }
}

fn tenancy_onboarding_routes(state: &AppState) -> axum::Router {
    oxy_api_tenancy::onboarding::routes(onboarding_state(state)).with_state(())
}

fn tenancy_onboarding_workspace_routes(state: &AppState) -> axum::Router {
    oxy_api_tenancy::onboarding::workspace_routes(onboarding_state(state)).with_state(())
}

fn notifications_routes(state: &AppState) -> axum::Router {
    oxy_api_notifications::routes(oxy_api_notifications::NotificationsState {
        caches: SemanticCaches::from_ref(state),
        run_queue: crate::runtime_host::run_queue(),
        live_builds: crate::custom_apps_contract_ports::live_builds(),
    })
    .with_state(())
}

fn identity_public_routes(state: &AppState) -> axum::Router {
    oxy_api_identity::public_routes(oxy_api_identity::IdentityPublicState {
        profile: ServeProfile::from_ref(state),
        observability: ObservabilityHandle::new(state.observability.clone()),
        notices: crate::notifications_ports::platform_notices(),
    })
    .with_state(())
}

/// `oxy-api-workspace-config`'s state: the platform database port its
/// `WorkspaceAdmin` guards read through and the workspace SQL port.
fn workspace_config_workspace_routes(state: &AppState) -> axum::Router {
    oxy_api_workspace_config::workspace_routes(oxy_api_workspace_config::WorkspaceConfigState {
        platform: PlatformDatabase::from_ref(state),
        sql: crate::workspace_sql::WorkspaceSqlAdapter::port(state.local_duckdb),
        secret_hooks: crate::custom_apps_contract_ports::project_secret_hooks(),
    })
    .with_state(())
}

/// `oxy-api-workspaces`' state: the authority port and platform database
/// `FactoryAccess` and the guards read through, and the custom-app caches the
/// staff lockdown clears.
fn workspaces_workspace_routes(state: &AppState) -> axum::Router {
    oxy_api_workspaces::workspace_routes(oxy_api_workspaces::WorkspacesState {
        authz: state.authz.clone(),
        platform: PlatformDatabase::from_ref(state),
        opener: crate::workspace_ports::workspace_opener(),
        caches: crate::custom_apps_contract_ports::app_cache_invalidation(),
    })
    .with_state(())
}
