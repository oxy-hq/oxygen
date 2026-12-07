//! The custom-app publish saga: publish, promote and rollback, their audit and
//! refusals, the console's moves of production's pointer, the dev seed's moves
//! and build history.
//!
//! **A sibling of `oxy-api-custom-apps`** (custom-apps split C10b, 2026-12-06),
//! mounted by `oxy-server`: it never names that crate, and that crate never
//! names it. What a publish needs from elsewhere arrives through the ports of
//! the `oxy_custom_apps::publisher::Publisher` that `oxy-server` builds (the
//! notifications domain's manifest rules, `ManifestChecks`; the serve path's
//! bundle cache, `BundleSeed`; the step ports B7 added). The staff and partner
//! consoles reach the saga through `oxy_surface_core::app_lifecycle`, whose one
//! implementation is [`app_lifecycle::Lifecycle`].
//!
//! **Routes.** Its console routes ([`console_routes`]) and the CI publish
//! ([`after_guard_routes`]) are handed into `oxy_api_custom_apps::routes`
//! (`PublishRoutes`), which mounts them where they have always been: the first
//! inside its `/customer-apps` guard stack, the second after it. The OIDC
//! exchange ([`public_routes`], [`public_route_roles`]) rides the public seam,
//! merged by `oxy-server` beside `oxy_api_custom_apps::public_routes`.

#![recursion_limit = "256"]

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, post};
use oxy_custom_apps::publisher::Publisher;
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};

/// The staff console's publish and unpublish, as the port the partner console
/// calls (moved from the serve group, custom-apps split B6b).
pub mod app_lifecycle;
/// What a build a sandbox agent token published may not do: the mark, and the
/// promote refusal (out of the `agent` group with domain CA3, 2026-12-02).
pub mod custom_apps_agent_built;
/// A sandbox agent token's draft to staging (moved from the sandboxes, B6a).
pub mod custom_apps_agent_draft;
/// The mark a sandbox agent token's publish leaves on its build, and its audit.
pub(crate) mod custom_apps_agent_publish;
pub mod custom_apps_build_history;
/// The console's moves of one app's production pointer, *Make Live*,
/// *Unpublish* and *promote latest*, and the error they share (moved from
/// `admin::apps::ops`, custom-apps split B6b).
pub mod custom_apps_console_moves;
/// `oxyc promote` / `oxyc rollback`, and the one function that moves
/// production's pointer for every writer.
pub mod custom_apps_promote;
pub mod custom_apps_publish;
/// The audit row of a bundle publish, and what one says of a publish token.
pub(crate) mod custom_apps_publish_audit;
pub mod custom_apps_publish_form;
pub mod custom_apps_publish_oidc;
pub mod custom_apps_publish_refusal;
pub mod custom_apps_sandbox_publish;
/// The dev seed's moves through the saga: the example app made live, and the
/// demo fixture's releases published and promoted (moved from the admin
/// group's seed, custom-apps split C10a).
pub mod custom_apps_seed_moves;

/// What a move queues a build's checks through (domain CA3): the org's flags
/// and the durable run queue. Publish and promote have no surface state to
/// carry the queue yet, so this is the one place here that names its adapter,
/// as the promote checks' production follow-up does, until S1's custom-apps
/// PR hands in `oxy-server`'s `runtime_host::run_queue()`.
pub(crate) fn build_checks_producer() -> oxy_custom_apps::build_checks::task::Producer<'static> {
    oxy_custom_apps::build_checks::task::Producer {
        flags: oxy_feature_flags::port(),
        queue: &agentic_runtime::run_queue::DurableRunQueue,
    }
}

/// The publish saga's routes in the staff console's `/customer-apps` nest,
/// mounted INSIDE `admin::apps::guarded`'s stack (so every one of its layers
/// covers them): promote and rollback (`custom_apps_promote`; environments
/// design §5.5a), and the trusted-publishing config (`custom_apps_publish_oidc`).
/// Each handler also refuses a sandbox agent token and a publish token where it
/// did before. Postgres, the object store and the apps' migration connections —
/// no working copy, so FleetOk with the nest.
pub fn console_routes(publisher: Publisher) -> Router {
    Router::new()
        // `{name}` is the environment that moves — the contract's `{to}` for a
        // promote.
        .route(
            "/{id}/environments/{name}/promote",
            post(custom_apps_promote::handlers::promote),
        )
        .route(
            "/{id}/environments/{name}/rollback",
            post(custom_apps_promote::handlers::rollback),
        )
        // Trusted-publishing config: register / list / remove the GitHub
        // workflows allowed to OIDC-publish this app.
        .route(
            "/{id}/publishers",
            get(custom_apps_publish_oidc::list_publishers)
                .post(custom_apps_publish_oidc::register_publisher),
        )
        .route(
            "/{id}/publishers/{publisher_id}",
            delete(custom_apps_publish_oidc::delete_publisher),
        )
        .with_state(publisher)
}

/// The one-way publish entry point, mounted in the `/customer-apps` nest AFTER
/// the guard stack: CI (or a local `oxyc publish`) uploads a built bundle
/// tarball.
///   * NOT app-admin-gated — authorization is decided INSIDE `publish()` by the
///     three gates (org officer, or a partner with manage_apps + assignment +
///     the client's consent, or staff-unless-locked).
///   * NOT blocked-while-acting — it is also the CI endpoint a publish token
///     reaches.
///
/// It remains behind the outer auth + `app_publish_token_scope` layers, so it
/// is always authenticated. Raised body limit — bundles are a few MB, over
/// axum's 2 MB default.
pub fn after_guard_routes(publisher: Publisher) -> Router {
    Router::new()
        .route(
            "/publish",
            post(custom_apps_publish::publish_handler)
                .layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .with_state(publisher)
}

/// Trusted-publishing OIDC exchange — unauthenticated by construction: the
/// GitHub Actions OIDC JWT in the Authorization header IS the credential.
/// Returns a short-lived, app-scoped publish token. On the public seam, at
/// `/api`.
pub fn public_routes() -> Router {
    Router::new().route(
        "/customer-apps/publish/oidc-exchange",
        post(custom_apps_publish_oidc::oidc_exchange_handler),
    )
}

/// The role of [`public_routes`]' one route: Postgres reads and writes only,
/// FleetOk.
pub fn public_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[RouteRoleDecl {
        method: "*",
        path: "/customer-apps/publish/oidc-exchange",
        role: RouteRole::FleetOk,
    }];
    ROLES
}
