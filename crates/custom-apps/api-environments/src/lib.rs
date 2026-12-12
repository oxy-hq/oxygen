//! Custom app environments: sandboxes, environment branches and schedules,
//! non-production, the caller's staging holds, an environment's planes, an
//! app's secrets, and a bundle's OLTP and Airhouse migrations.
//!
//! **A sibling of `oxy-api-custom-apps`** (custom-apps split C6), mounted by
//! `oxy-server`: it never names that crate, and that crate never names this
//! one. What the rest of the custom-app surface needs from here arrives
//! through ports `oxy-server` wires (`oxy_custom_apps::publisher`'s
//! `OltpInstalls`, `ScheduleReconcile` and `QueuedMigrations`,
//! `oxy_custom_apps_runtime::env_policy::EnvBranchHomes`), and what this crate
//! needs of the rest through ports as well (`Publisher`, `SandboxTokenAudit`).
//!
//! **Routes.** [`console_routes`] are handed to `oxy_api_custom_apps::routes`,
//! which merges them inside the `/customer-apps` nest's guard stack
//! (`admin::apps::guarded`), where they have always been: every layer of that
//! stack still covers them, in the same order. [`workspace_routes`] ride the
//! workspace seam beside `oxy_api_custom_apps::workspace_routes`, behind the
//! same `WorkspaceAdmin` guard each handler takes. Every route is FleetOk.

// Every surface crate root declares it (`oxy-server`'s `recursion_limit_guard`):
// a handler's future nests deep enough to need it.
#![recursion_limit = "256"]

use axum::Router;
use axum::extract::FromRef;
use axum::routing::{delete, get, post, put};
use oxy_access::PlatformDatabase;
use oxy_custom_apps::publisher::Publisher;
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};
use task_queue::EnvironmentsQueue;

pub mod custom_apps_env_branch;
pub mod custom_apps_env_schedules;
/// A bundle's OLTP and Airhouse migrations: a sandbox's schema, a staging or
/// environment branch, an Airhouse overlay, a catalog install.
pub mod custom_apps_migrations;
pub mod custom_apps_nonproduction;
pub mod custom_apps_sandboxes;
pub mod custom_apps_secrets;
pub mod custom_apps_staging_held;
pub mod task_queue;

/// What this crate's routes take from router state: the platform database the
/// `WorkspaceAdmin` guard reads, and the publish saga's carrier the sandboxes,
/// planes, resets, schedules and secrets act through. Both required; built by
/// `oxy-server` (`custom_apps_seams`).
#[derive(Clone)]
pub struct EnvironmentsState {
    pub platform: PlatformDatabase,
    pub publisher: Publisher,
    /// The task queue a sandbox's create, planes change, reset and delete
    /// enqueue on (`runtime_host::task_queue()`, ac1f-5).
    pub task_queue: EnvironmentsQueue,
}

impl FromRef<EnvironmentsState> for EnvironmentsQueue {
    fn from_ref(state: &EnvironmentsState) -> Self {
        state.task_queue.clone()
    }
}

impl FromRef<EnvironmentsState> for PlatformDatabase {
    fn from_ref(state: &EnvironmentsState) -> Self {
        state.platform.clone()
    }
}

impl FromRef<EnvironmentsState> for Publisher {
    fn from_ref(state: &EnvironmentsState) -> Self {
        state.publisher.clone()
    }
}

/// The console's environment routes, relative to `/api/customer-apps`, over
/// `state`. `oxy-api-custom-apps` merges them inside its guard stack.
pub fn console_routes(state: EnvironmentsState) -> Router {
    Router::new()
        // What the caller's own staging requests held, newest first —
        // the console's staging banner. 404 unless oxy-authz lets the
        // caller open the app's staging. See `custom_apps_staging_held`.
        .route(
            "/{id}/staging/held",
            get(custom_apps_staging_held::list_held),
        )
        // App-scoped secrets (`apps/<app_id>/<KEY>` — the namespace
        // `ctx.env` reads). The list is reconciled against what the
        // active build DECLARES, so a fresh deploy says which keys are
        // still missing instead of failing at the first invocation.
        // Creation lives only here and on the tenant twin: the project
        // secrets API rejects `/` in a name, which is why an app secret
        // had no write path at all. See `custom_apps_secrets`.
        .route(
            "/{id}/secrets",
            get(custom_apps_secrets::admin_list).post(custom_apps_secrets::admin_set),
        )
        .route(
            "/{id}/secrets/{key}",
            delete(custom_apps_secrets::admin_delete),
        )
        .route(
            "/{id}/secrets/{key}/value",
            get(custom_apps_secrets::admin_reveal),
        )
        // Sandbox environments (`dev-<handle>`): create, list, show and
        // delete — see `custom_apps_sandboxes` and
        // `internal-docs/custom-app-sandboxes.md` §5.1. Postgres only (the
        // teardown is a queued task), so FleetOk like the rest of the nest.
        // Registered above the four layers so all of them cover it;
        // each handler then also requires `Action::AppNonProduction` over
        // the app and refuses a publish token. The app id is named `id`
        // because `enforce_app_scope` reads it by that name.
        .route(
            "/{id}/environments",
            get(custom_apps_sandboxes::handlers::list)
                .post(custom_apps_sandboxes::handlers::create),
        )
        .route(
            "/{id}/environments/{name}",
            get(custom_apps_sandboxes::handlers::show)
                .delete(custom_apps_sandboxes::handlers::delete),
        )
        // The OLTP schema difference between a sandbox's own branch and
        // production (`oxyc env diff`): Postgres reads only, FleetOk with
        // the nest, admitted through `show`'s door.
        .route(
            "/{id}/environments/{name}/diff",
            get(custom_apps_sandboxes::handlers::diff),
        )
        // Choose an environment's plane modes (`PUT …/planes`, the body
        // replaces the stored object) and put planes back (`POST
        // …/reset`): see `custom_apps_sandboxes::{planes, reset}`.
        // Postgres only (a row write, and a queued run when a reset
        // ships one) — FleetOk with the nest. Registered above the four
        // layers so all of them cover it; each handler then asks the
        // delete door (`Door::Sandbox`): a person who may open the
        // environment, or a sandbox agent token for a sandbox it
        // created. Production is `409 production_has_no_planes`.
        .route(
            "/{id}/environments/{name}/planes",
            put(custom_apps_sandboxes::planes::set),
        )
        .route(
            "/{id}/environments/{name}/reset",
            post(custom_apps_sandboxes::reset::reset),
        )
        // A non-production environment's schedules switch (off by
        // default) and its rows: read it back, or flip it and
        // reconcile the rows. Postgres only — FleetOk with the nest.
        // See `custom_apps_env_schedules`.
        .route(
            "/{id}/environments/{name}/schedules",
            get(custom_apps_env_schedules::handlers::show)
                .put(custom_apps_env_schedules::handlers::set),
        )
        .with_state(state)
}

/// The workspace-scoped routes, relative to the `/{workspace_id}` nest:
/// creating an app secret from the tenant side (`apps/<app_id>/<KEY>`), and
/// sharing a workspace secret with apps (`custom_apps_secrets::workspace_shared`).
///
/// POST only for the secret: list / reveal / rotate / delete already work on the
/// project-secrets routes, which address a row by id and so never hit the name
/// validator that rejects the `/`. Same handler as the staff
/// `/customer-apps/{id}/secrets` mount, with a `WorkspaceAdmin` guard and a check
/// that the app belongs to the workspace in the path. Postgres only, so FleetOk.
/// `state` is applied inside (domain S1).
pub fn workspace_routes(state: EnvironmentsState) -> Router {
    Router::new()
        .route(
            "/custom-apps/{app_id}/secrets",
            post(custom_apps_secrets::workspace_set),
        )
        .route(
            "/shared-secrets",
            get(custom_apps_secrets::workspace_shared::list),
        )
        .route(
            "/shared-secrets/{secret_id}",
            put(custom_apps_secrets::workspace_shared::share),
        )
        .with_state(state)
}

const fn fleet(path: &'static str) -> RouteRoleDecl {
    RouteRoleDecl {
        method: "*",
        path,
        role: RouteRole::FleetOk,
    }
}

/// What [`workspace_routes`] declares, relative to the `/{workspace_id}` nest.
/// The console's routes are covered by `oxy_api_custom_apps::route_roles`'
/// `/customer-apps/{*rest}`.
pub fn workspace_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/custom-apps/{app_id}/secrets"),
        fleet("/shared-secrets"),
        fleet("/shared-secrets/{secret_id}"),
    ];
    ROLES
}

/// The deployment's master key, which seals secrets at rest and from which
/// the provenance MACs' per-org keys derive: the migrations sign an applied
/// file's provenance with it. A private copy of `oxy-api-custom-apps`'
/// (custom-apps split C6), read the same way.
pub(crate) fn master_key() -> [u8; 32] {
    oxy_platform::secrets::get_encryption_key()
}
