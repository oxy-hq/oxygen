//! Custom Apps launcher surface: the reads a person, the Oxygen home and a
//! bundle's shell make, cut out of `oxy-api-custom-apps` in custom-apps split
//! C11a (2026-12-11), a sibling `oxy-server` mounts.
//!
//! - [`me_apps`]: the mobile home screen's app list (`/me/apps`).
//! - [`appearance`]: a person's light/dark mode (`/me/appearance`, and the
//!   shell's `/projects/{id}/shell-context/mode`).
//! - [`home_widgets`]: each app's live cards on the Oxygen home, a person's
//!   home preferences and the org's home layout.
//! - [`workspace_custom_apps`]: the workspace's own app list
//!   (`/{workspace_id}/custom-apps`), whose `?verdict=true` asks the console's
//!   evaluator through the `AppVerdicts` port (`oxy_custom_apps::verdicts`).
//! - [`custom_apps_shell_context`], [`custom_apps_debug`]: the bundle shell's
//!   bootstrap and the admins' diagnostic snapshot.
//! - [`custom_apps_activity`]: the bundle SDK's event ingest. The Activity
//!   tab's reads stayed with the console (`admin::apps::activity`).
//! - [`gates`]: the data-plane gate chain the shell, appearance and the event
//!   ingest share (the console's `custom_apps_gates`; the agent piece keeps its
//!   own twin under that name).
//!
//! Mounted by the `oxy-server` composition root through these seams, each
//! concrete over [`LauncherState`] (domain S1), which `oxy-server` builds from
//! `AppState` and applies here:
//!
//! - [`routes`] on `SurfaceSeams::api` (authenticated, cloud only), merged
//!   beside the console's tree, with [`route_roles`];
//! - [`workspace_routes`] on `SurfaceSeams::workspace`, with
//!   [`workspace_route_roles`];
//! - [`public_routes`] on `SurfaceSeams::public`, with **no** auth layer: each
//!   handler authenticates inline, before it looks the app up.

// A surface crate's handlers await deep futures (the gate, the home widgets'
// function runs) whose layout can pass rustc's default query depth of 128 in
// the release build (`oxy-server`'s `recursion_limit_guard`).
#![recursion_limit = "256"]

pub mod appearance;
pub mod custom_apps_activity;
pub mod custom_apps_debug;
pub mod custom_apps_shell_context;
pub mod gates;
pub mod home_widgets;
pub mod me_apps;
mod state;
pub mod workspace_custom_apps;

pub use state::LauncherState;

use axum::Router;
use axum::routing::{get, post};
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};

const FLEET: RouteRole = RouteRole::FleetOk;

const fn fleet(path: &'static str) -> RouteRoleDecl {
    RouteRoleDecl {
        method: "*",
        path,
        role: FLEET,
    }
}

/// The authenticated routes: the person's own apps and appearance, and the
/// Oxygen home. Merged by `oxy-server` beside the console's tree
/// (`custom_apps_api_routes`) before the auth stack is applied
/// (`SurfaceSeams::api`, cloud mode only), so they inherit it exactly as they
/// did in `oxy-api-custom-apps`. `state` is applied inside (domain S1).
pub fn routes(state: LauncherState) -> Router {
    let platform = &state.platform.clone();
    Router::new()
        .merge(org_home_routes(platform))
        // The mobile home screen.
        .route("/me/apps", get(me_apps::list_openable_apps))
        // The person's light/dark mode, which Oxygen and every app follow
        // (`appearance`). Postgres only.
        .route(
            "/me/appearance",
            get(appearance::routes::get_mine).put(appearance::routes::put_mine),
        )
        // Each app's live cards on the Oxygen home (`home_widgets`).
        .route("/home/widgets", get(home_widgets::list))
        // A person's own choices about the home: widgets hidden, Today shown.
        .route(
            "/home/preferences",
            get(home_widgets::preferences::get_preferences)
                .put(home_widgets::preferences::put_preferences),
        )
        .route(
            "/home/widgets/{app_id}/{widget}/actions/{action}",
            post(home_widgets::press),
        )
        .with_state(state)
}

/// The org's home layout (`home_widgets::layout_routes`): behind
/// `org_middleware` alone, so it is layered on its own router, not on the
/// flat routes beside it in [`routes`].
fn org_home_routes(platform: &oxy_access::PlatformDatabase) -> Router<LauncherState> {
    Router::new()
        .nest("/orgs/{org_id}/home", home_widgets::layout_routes::router())
        .layer(axum::middleware::from_fn_with_state(
            platform.clone(),
            oxy_access::org_context::org_middleware,
        ))
}

/// What [`routes`] declares about pod placement: all FleetOk (Postgres reads,
/// a home widget's function through the function runtime — no working copy).
/// Relative to the tree the seam merges into; the router adds the `/api` prefix.
pub fn route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/me/apps"),
        fleet("/me/appearance"),
        fleet("/home/widgets"),
        fleet("/home/preferences"),
        fleet("/home/widgets/{app_id}/{widget}/actions/{action}"),
        fleet("/orgs/{org_id}/home"),
        fleet("/orgs/{org_id}/home/layout"),
    ];
    ROLES
}

/// The workspace-scoped routes: the workspace's own app list. Its app and
/// shared secrets are `oxy-api-custom-apps-environments`' (`workspace_routes`
/// there), mounted by `oxy-server` beside this. `state` is applied inside
/// (domain S1).
pub fn workspace_routes(state: LauncherState) -> Router {
    Router::new()
        .route("/custom-apps", get(workspace_custom_apps::list_custom_apps))
        .with_state(state)
}

/// What [`workspace_routes`] declares, relative to the `/{workspace_id}` nest.
pub fn workspace_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[fleet("/custom-apps")];
    ROLES
}

/// The routes that authenticate inline and so sit outside the auth stack,
/// merged by `oxy-server` into the custom-app public tree
/// (`custom_apps_public_routes`). `state` is applied inside (domain S1).
pub fn public_routes(state: LauncherState) -> Router {
    Router::new()
        // Diagnostic snapshot for admins — what the server sees about this app +
        // its manifest. Same cookie-auth + org-membership gate; human inspection
        // only, shape not guaranteed stable.
        .route(
            "/customer-apps/{org_slug}/{app_slug}/debug",
            get(custom_apps_debug::get_debug),
        )
        // Shell bootstrap for `@oxy-hq/sdk/shell` chrome inside bundles:
        // workspace/org identity + published-apps list + host-aware product links.
        // Pure Postgres reads behind the data-plane gate chain.
        .route(
            "/projects/{project_id}/shell-context",
            get(custom_apps_shell_context::get_shell_context),
        )
        // The person's light/dark mode for the shell: re-read when a tab is
        // shown again, written by the shell's switch (`appearance`). The same
        // gate chain, then one Postgres row; never cached.
        .route(
            "/projects/{project_id}/shell-context/mode",
            get(appearance::routes::get_for_app).put(appearance::routes::put_for_app),
        )
        // Bundle-SDK custom event ingest — `useTrackEvent("name", {...})`. Shares
        // the data-plane gate chain with `/query`. See `custom_apps_activity::post_event`.
        .route(
            "/customer-apps/{project_id}/events",
            post(custom_apps_activity::post_event),
        )
        // `GET` on the same path (an event's chain, `?root=`) is
        // `oxy-api-custom-apps-data`'s (`public_routes` there), merged beside
        // this tree on the public seam by `oxy-server`. The path parameter is
        // the same, `{project_id}`, so axum merges the two methods into one
        // route; its role is declared here, once.
        .with_state(state)
}

/// Every route [`public_routes`] mounts, and which pod may serve it. All
/// FleetOk: Postgres and the build store, which every replica has. Paths are
/// absolute: the public seam merges this tree at the `/api` root.
pub fn public_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/customer-apps/{org_slug}/{app_slug}/debug"),
        fleet("/projects/{project_id}/shell-context"),
        fleet("/projects/{project_id}/shell-context/mode"),
        fleet("/customer-apps/{project_id}/events"),
    ];
    ROLES
}

// Last in the file on purpose: `oxy-route-catalog`'s build script reads a file only up to
// its first `#[cfg(test)]`, and the route builders above must be in what it reads.
#[cfg(test)]
pub(crate) use oxy_surface_core::agent_fixture as custom_apps_agent_fixture;

/// What the custom-app gate authenticates through (domain CA5): the server's
/// enforcer (`oxy_access::enforcer()`) and oxy-authn's authenticator over this
/// process's platform. A private copy, as every custom-app surface keeps one
/// (custom-apps split C11, decision D5).
pub(crate) fn gate_auth() -> oxy_custom_apps::gate::GateAuth {
    oxy_custom_apps::gate::GateAuth {
        authz: oxy_access::enforcer(),
        authn: oxy_authn::gate_authn::request_authenticator(oxy_authn::ports::AuthPlatform::new(
            oxy_platform::ProcessPlatformDb,
        )),
        hosts: oxy_host_dispatch::hosts::current(),
        platform: platform_database(),
        mark_surface: oxy_telemetry::sentry_filter::mark_custom_app_surface,
    }
}

/// This process's platform database, as `oxy-custom-apps` connects to it
/// (`oxy_custom_apps::PlatformDatabase`).
pub(crate) fn platform_database() -> oxy_custom_apps::PlatformDatabase {
    std::sync::Arc::new(oxy_platform::ProcessPlatformDb)
}
