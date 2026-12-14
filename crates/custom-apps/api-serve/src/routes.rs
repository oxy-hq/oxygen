//! The routes this surface hands `oxy-server` beside `/customer-apps/{*path}`
//! ([`crate::serve_dispatch`], mounted on the outer router): its public tree
//! and its console routes. Both left `oxy-api-custom-apps`' trees with the
//! serve group (custom-apps split C7); paths, auth and pod placement are the
//! ones they had there.

use std::sync::Arc;

use axum::Router;
use axum::extract::FromRef;
use axum::routing::get;
use oxy_access::PlatformDatabase;
use oxy_custom_apps::custom_domains::DomainRoutes;
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};

use crate::{custom_apps_tail, custom_domains, health, session_insights_routes};

/// What [`public_routes`] takes from router state, built by `oxy-server` and
/// applied inside. Every field is required: a mount without one does not
/// compile.
#[derive(Clone)]
pub struct ServePublicState {
    /// The platform database port the TLS edge's question reads through.
    pub platform: PlatformDatabase,
    /// How a custom domain is normalized and routed (`oxy-server`'s
    /// `HostDispatchDomainRoutes`, custom-apps split C7-prep).
    pub domain_routes: Arc<dyn DomainRoutes>,
}

impl FromRef<ServePublicState> for PlatformDatabase {
    fn from_ref(state: &ServePublicState) -> Self {
        state.platform.clone()
    }
}

impl FromRef<ServePublicState> for Arc<dyn DomainRoutes> {
    fn from_ref(state: &ServePublicState) -> Self {
        state.domain_routes.clone()
    }
}

/// The routes that authenticate inline and so sit outside the auth stack,
/// merged by `oxy-server` on `SurfaceSeams::public`, beside
/// `oxy_api_custom_apps::public_routes`.
///
/// External liveness for ONE published custom app authenticates inline
/// (session cookie or bearer token), and the token is mandatory: auth runs
/// before the app lookup, so an unauthenticated caller gets 401 whether or not
/// the app exists, which keeps it from becoming an app-enumeration oracle. Two
/// forms: slug-explicit (pollable from the admin host, one monitor for every
/// app) and Host-resolved (`/customer-apps/health` on an
/// `<org>--<slug>.customer-apps.<zone>` subdomain, where `/api/*` is the only
/// prefix the subdomain rewrite passes through). NOT a k8s probe — see the
/// [`health`] module docs.
///
/// Custom domains: the sign-in handoff (authorize on the product host, session
/// on the custom domain — each checks which host it is on) and the TLS edge's
/// "may I issue for this name?". Each is a browser navigation or an edge probe
/// that authenticates inline or not at all; all Postgres reads behind the
/// resolver cache, so FleetOk.
pub fn public_routes(state: ServePublicState) -> Router {
    Router::new()
        .route(
            "/customer-apps/{org_slug}/{app_slug}/health",
            get(health::get_health),
        )
        .route("/customer-apps/health", get(health::get_health_for_host))
        .route(
            "/custom-domains/authorize",
            get(custom_domains::handoff::authorize),
        )
        .route(
            "/custom-domains/session",
            get(custom_domains::handoff::session),
        )
        .route(
            "/custom-domains/tls-ask",
            get(custom_domains::handoff::tls_ask),
        )
        // Session insights' console reads, each behind an app-admin check.
        .merge(session_insights_routes::session_insights_routes())
        .with_state(state)
}

const fn fleet(path: &'static str) -> RouteRoleDecl {
    RouteRoleDecl {
        method: "*",
        path,
        role: RouteRole::FleetOk,
    }
}

/// Every route [`public_routes`] mounts, and which pod may serve it: all
/// FleetOk (health reads the build store and Postgres; the custom-domain
/// routes are Postgres reads behind the resolver cache; the session insights'
/// reads are ClickHouse, the build store and the asset bucket). Paths are absolute:
/// the public seam merges this tree at the `/api` root.
pub fn public_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/customer-apps/{org_slug}/{app_slug}/health"),
        fleet("/customer-apps/health"),
        fleet("/custom-domains/authorize"),
        fleet("/custom-domains/session"),
        fleet("/custom-domains/tls-ask"),
        fleet("/customer-apps/{org_slug}/{app_slug}/replays"),
        fleet("/customer-apps/{org_slug}/{app_slug}/replays/{recording_id}"),
        fleet("/customer-apps/{org_slug}/{app_slug}/replays/live"),
        fleet("/customer-apps/{org_slug}/{app_slug}/replays/facets"),
        fleet("/customer-apps/{org_slug}/{app_slug}/forms"),
        fleet("/customer-apps/{org_slug}/{app_slug}/forms/fields"),
        fleet("/customer-apps/{org_slug}/{app_slug}/heatmap"),
        fleet("/customer-apps/{org_slug}/{app_slug}/heatmap/screens"),
        fleet("/customer-apps/{org_slug}/{app_slug}/insights/ai"),
    ];
    ROLES
}

/// The console routes, relative to `/customer-apps`: built by `oxy-server` and
/// handed to `oxy_api_custom_apps::routes`, which merges them inside
/// `admin::apps::guarded` where they have always been, so the guard stack and
/// its order are unchanged. They take no router state. Placed by the console's
/// `/customer-apps/{*rest}` FleetOk wildcard, as before.
pub fn console_routes<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        // Live tail of one environment's function invocations (SSE) — see
        // `custom_apps_tail`. FleetOk with the nest: producers `NOTIFY` and
        // every replica `LISTEN`s, so any replica holds the stream whichever
        // process runs the function. Under the four layers; the handler then
        // asks production for an app admin and every other environment for
        // `Action::AppNonProduction`.
        .route(
            "/{id}/environments/{name}/tail",
            get(custom_apps_tail::handler::tail),
        )
        // The email and notifications an environment captured instead of
        // sending (its messages plane's `capture`), newest first: objects of
        // its own storage silo, read from the object store. FleetOk with the
        // nest, and the tail's door: `custom_apps_tail::outbox`.
        .route(
            "/{id}/environments/{name}/outbox",
            get(custom_apps_tail::outbox::list),
        )
}
