//! Onboarding HTTP surface: connecting an org's GitHub repository,
//! LLM-key and warehouse-credential readiness checks, and warehouse data-file
//! uploads.
//!
//! - [`dto`]: request/response serde types shared across handlers.
//! - [`ops`]: internal database, filesystem, and multipart helpers plus the
//!   upload size constants.
//! - [`airhouse`]: on a cloud role, uploads and the demo dataset load into
//!   the workspace's Airhouse instead of its checkout.
//! - [`handlers`]: the HTTP handler functions themselves.

mod airhouse;
mod dto;
mod github_import;
mod handlers;
mod ops;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::extract::FromRef;
use axum::middleware::from_fn_with_state;
use axum::routing::{get, post};
use oxy_server_authz::org_context::org_middleware;
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};
use oxy_surface_core::sub_states::ServeProfile;

pub use handlers::*;
pub use ops::MAX_UPLOAD_BODY_BYTES;

/// Org-scoped onboarding routes: connect the org's GitHub repository. There
/// is no demo or blank workspace: a workspace exists only once a repository
/// backs it (`internal-docs/factory-retirement.md` phase 6). These live at `/orgs/{org_id}/onboarding/*` and
/// carry `org_middleware`, mirroring oxy-app's `build_org_routes` (where they
/// used to live): it reads the `{org_id}` path param and inserts the
/// `OrgContext` that `OrgWorkspaceProvisioner` — and `setup_github`'s cross-org
/// namespace check — depend on. Merged at the protected-tree root by
/// `oxy-server` via the `SurfaceSeams::api` seam.
///
/// Every route this crate mounts, and which pod may serve it.
///
/// Stated here rather than at the mount because `oxy-app` owns `RoleRouter` and
/// cannot see these handlers — the same reason `agentic-http` carries
/// `router_roles()`. Paths are absolute: both seams MERGE this crate rather than
/// nesting it, so there is no prefix to join against.
///
/// The org-scoped `github` import is FleetOk: it records the repository on the
/// row, checks for `config.yml` through the GitHub API and queues a compile
/// from git, so nothing touches a disk (it used to clone onto the Factory's).
///
/// The workspace-scoped half ([`workspace_route_roles`]) is all FleetOk: the
/// readiness and GitHub-setup checks read the compiled revision, the key check
/// calls the provider, and on a cloud role the upload loads into the
/// workspace's Airhouse and writes nothing to a checkout (it writes into the
/// working copy only on `OXY_ROLE=all`, which serves every route itself).
pub fn route_roles() -> &'static [RouteRoleDecl] {
    &[RouteRoleDecl {
        method: "POST",
        path: "/orgs/{org_id}/onboarding/github",
        role: RouteRole::FleetOk,
    }]
}

/// The workspace-scoped half, merged inside the `/{workspace_id}` nest. Paths
/// are relative to that nest, which is where the seam merges them.
pub fn workspace_route_roles() -> &'static [RouteRoleDecl] {
    const FLEET: RouteRole = RouteRole::FleetOk;
    &[
        RouteRoleDecl {
            method: "GET",
            path: "/onboarding-readiness",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "GET",
            path: "/onboarding/github-setup",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/onboarding/test-llm-key",
            role: FLEET,
        },
        RouteRoleDecl {
            method: "POST",
            path: "/onboarding/upload-warehouse-files",
            role: FLEET,
        },
    ]
}

/// The org half, at `/orgs/{org_id}/onboarding`, behind `org_middleware`.
///
/// Concrete over its own state (domain S1): [`OnboardingState`], applied here,
/// so the router never names `AppState`. `oxy-server` builds it from its
/// `AppState` at the mount (`state_seams`); `org_middleware` is mounted with
/// its platform database port.
pub fn routes(state: OnboardingState) -> Router {
    Router::new()
        .nest("/orgs/{org_id}/onboarding", global_onboarding_routes())
        .layer(from_fn_with_state(state.platform.clone(), org_middleware))
        .with_state(state)
}

/// The router state of [`routes`] and [`workspace_routes`]: the compile ports
/// a GitHub import queues its first compile through, the serve profile the
/// readiness and setup reads answer local mode from, the platform database
/// the `OrgWorkspaceProvisioner` and `WorkspaceAdmin` guards read their facts
/// through, and the run queue the workspace-ready notice's delivery is queued
/// through.
#[derive(Clone)]
pub struct OnboardingState {
    pub compile_host: oxy_compile::CompileHost,
    pub profile: ServeProfile,
    pub platform: oxy_server_authz::PlatformDatabase,
    pub run_queue: std::sync::Arc<oxy_notifications::ports::DeliveryQueue>,
}

impl FromRef<OnboardingState> for ServeProfile {
    fn from_ref(state: &OnboardingState) -> Self {
        state.profile.clone()
    }
}

impl FromRef<OnboardingState> for oxy_server_authz::PlatformDatabase {
    fn from_ref(state: &OnboardingState) -> Self {
        state.platform.clone()
    }
}

fn global_onboarding_routes() -> Router<OnboardingState> {
    Router::new().route("/github", post(setup_github))
}

/// Workspace-scoped onboarding routes (readiness checks, LLM-key test,
/// warehouse file uploads). Merged INSIDE the `/{workspace_id}` nest by
/// `oxy-server` via the workspace seam, so they inherit `workspace_middleware`
/// (which resolves the workspace context) exactly as they did when they lived in
/// `build_workspace_routes`.
///
/// Concrete over [`OnboardingState`] (domain S1), applied here.
pub fn workspace_routes(state: OnboardingState) -> Router {
    surface_workspace_routes().with_state(state)
}

/// [`workspace_routes`] before its state is applied.
fn surface_workspace_routes() -> Router<OnboardingState> {
    Router::new()
        .route("/onboarding-readiness", get(onboarding_readiness))
        .route("/onboarding/github-setup", get(github_setup))
        .nest("/onboarding", build_onboarding_routes())
}

/// The upload-bearing subtree. `DefaultBodyLimit` is applied on the whole nested
/// Router (not an individual `MethodRouter`) — the latter can interact
/// unexpectedly with outer CORS preflight handling on axum 0.8.
fn build_onboarding_routes() -> Router<OnboardingState> {
    Router::new()
        .route("/test-llm-key", post(test_llm_key))
        .route("/upload-warehouse-files", post(upload_warehouse_files))
        .layer(DefaultBodyLimit::max(MAX_UPLOAD_BODY_BYTES))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The surface's state, as `oxy-server` builds it in cloud mode. Building
    /// a router never reaches any of it.
    fn test_state() -> OnboardingState {
        OnboardingState {
            compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(),
            profile: ServeProfile {
                enterprise: true,
                internal: false,
                mode: oxy_shared::serve_mode::ServeMode::Cloud,
                startup_cwd: std::path::PathBuf::new(),
            },
            platform: crate::workspace_ports::platform_db(),
            run_queue: std::sync::Arc::new(agentic_runtime::run_queue::DurableRunQueue),
        }
    }

    /// axum 0.8 checks for route conflicts eagerly as a router is built, so just
    /// constructing each seam's Router is enough to catch a duplicate/overlapping
    /// path or a bad pattern within this surface — no server, no DB, no state.
    #[test]
    fn routes_build_without_conflict() {
        let _ = routes(test_state());
        let _ = workspace_routes(test_state());
    }

    /// This surface rides BOTH seams, so reproduce both merge points against
    /// stand-ins of oxy-app's real trees — a conflict (or a mis-shaped path that
    /// collides with the org / workspace tree) then surfaces here in CI, where
    /// axum panics eagerly on `.merge`, instead of as a boot panic in prod. The
    /// composed router is otherwise only built from `main.rs`, never in a test.
    ///
    /// The stand-ins are hand-maintained substitutes for `build_global_routes` /
    /// `build_workspace_routes` (which take a DB-backed router state and can't be built
    /// cheaply here); keep them in sync. `routes()` MUST nest under `/orgs/{org_id}`
    /// — `org_middleware` needs the `{org_id}` param and `role_manifest` pins these
    /// `IdeOnly` by that exact path — so the global stand-in mounts the org tree it
    /// merges into.
    #[test]
    fn merges_into_the_two_seam_trees_without_conflict() {
        use axum::routing::get;
        async fn h() {}

        // SurfaceSeams::api seam: the protected-tree root, which nests /orgs/{org_id}.
        let root: Router = Router::new()
            .nest("/orgs/{org_id}", Router::new().route("/members", get(h)))
            .merge(routes(test_state()));

        // SurfaceSeams::workspace seam: inside the /{workspace_id} nest.
        let workspace: Router = Router::new()
            .route("/details", get(h))
            .merge(workspace_routes(test_state()));

        let _ = (root, workspace);
    }
}
