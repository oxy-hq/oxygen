//! Custom Apps data surface: app events and the OLTP change stream, cut out
//! of `oxy-api-custom-apps` in custom-apps split C5. A sibling surface that
//! `oxy-server` mounts; it names the custom-app cores and the infrastructure
//! its relays use, never `oxy-api-custom-apps`.
//!
//! - [`app_events`]: the relay that moves an org's outbox into the platform's
//!   event store and fans each event out to its listeners, the table tracker,
//!   deliveries, retention, the log copy in Airhouse, and the staff event routes
//!   `oxyc events` calls ([`public_routes`]).
//! - [`oltp_changes`]: the OLTP change stream: capture installed at a
//!   production promote, the relay that ships the log to Airhouse, resync and
//!   status.
//!
//! What the functions group asks of app events is
//! `oxy_custom_apps_data::ports::AppEventsHost`
//! ([`app_events::host_port::PlatformAppEventsHost`]), and what the staff
//! console asks of the change stream `OltpChangeStatus`
//! ([`oltp_changes::PlatformOltpChangeStatus`]): `oxy-server` wires both. The
//! relays' executors, sweeps and the event routes are mounted by
//! `oxy-server`'s `custom_apps_seams`. Every module path holds
//! `custom_apps`, so the custom-app Sentry filter applies to it.

// A surface crate's futures (the relays, the table tracker, the event routes)
// can pass rustc's default type-layout query depth of 128 in a release build,
// as `oxy-api-custom-apps`' did (oxy-server's `recursion_limit_guard`).
#![recursion_limit = "256"]

mod events;
mod oltp;
pub mod task_queue;

pub use events::app_events;
pub use oltp::oltp_changes;

use axum::Router;
use axum::routing::{get, post, put};
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};

const FLEET: RouteRole = RouteRole::FleetOk;

const fn fleet(path: &'static str) -> RouteRoleDecl {
    RouteRoleDecl {
        method: "*",
        path,
        role: FLEET,
    }
}

/// The routes that authenticate inline and so sit outside the auth stack,
/// merged on `SurfaceSeams::public` beside `oxy-api-custom-apps`' public
/// tree at the `/api` root.
///
/// `GET /customer-apps/{project_id}/events` (an event's chain, `?root=`)
/// shares its path with the bundle SDK's event ingest, `POST`, which is
/// `oxy-api-custom-apps`'s: the parameter is `{project_id}` in both, so the
/// merged tree holds one route with both methods, and its role is declared
/// there, once (not in [`public_route_roles`]).
///
/// Over `queue`, the task queue a redelivery, a replay and a table resync
/// enqueue their runs on (oxy-server's one adapter, ac1f-5).
pub fn public_routes(queue: task_queue::DataQueue) -> Router {
    Router::new()
        .route(
            "/customer-apps/{project_id}/events",
            get(app_events::api::handlers::list_chain),
        )
        // App events, the staff endpoints `oxyc events` calls
        // (`app_events::api`): who publishes what and each listener's health,
        // one event and its chain, an app's feed and dead letters, and the
        // tools that redeliver, replay, discard and purge, and switch an
        // environment's events. Inline authentication and oxy-authz roles,
        // like the slug reads above; Postgres plus, for one event's body and a
        // purge, the org's OLTP store: FleetOk.
        .route(
            "/customer-apps/{org_slug}/events/types",
            get(app_events::api::handlers::list_types),
        )
        .route(
            "/customer-apps/{org_slug}/events/find",
            get(app_events::api::handlers::find_event),
        )
        .route(
            "/customer-apps/{org_slug}/events/redeliver",
            post(app_events::api::handlers::redeliver_bulk),
        )
        .route(
            "/customer-apps/{org_slug}/events/replay",
            post(app_events::api::handlers::replay_events),
        )
        .route(
            "/customer-apps/{org_slug}/events/discard",
            post(app_events::api::handlers::discard_deliveries),
        )
        .route(
            "/customer-apps/{org_slug}/events/purge",
            post(app_events::api::handlers::purge_events),
        )
        .route(
            "/customer-apps/{org_slug}/events/{event_id}",
            get(app_events::api::handlers::show_event),
        )
        .route(
            "/customer-apps/{org_slug}/events/{event_id}/redeliver",
            post(app_events::api::handlers::redeliver_event),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/events/feed",
            get(app_events::api::handlers::app_feed),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/events/dead",
            get(app_events::api::handlers::app_dead),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/events/resync",
            post(app_events::api::handlers::resync_tables),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/environments/{environment}/events",
            put(app_events::api::handlers::set_events_switch),
        )
        .with_state(queue)
}

/// Every route [`public_routes`] mounts but the shared
/// `/customer-apps/{project_id}/events` (declared by `oxy-api-custom-apps`),
/// and which pod may serve it. All FleetOk: Postgres plus, for one event's body
/// and a purge, the org's OLTP store. Paths are absolute: the public seam
/// merges this crate at the `/api` root.
pub fn public_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/customer-apps/{org_slug}/events/types"),
        fleet("/customer-apps/{org_slug}/events/find"),
        fleet("/customer-apps/{org_slug}/events/redeliver"),
        fleet("/customer-apps/{org_slug}/events/replay"),
        fleet("/customer-apps/{org_slug}/events/discard"),
        fleet("/customer-apps/{org_slug}/events/purge"),
        fleet("/customer-apps/{org_slug}/events/{event_id}"),
        fleet("/customer-apps/{org_slug}/events/{event_id}/redeliver"),
        fleet("/customer-apps/{org_slug}/{app_slug}/events/feed"),
        fleet("/customer-apps/{org_slug}/{app_slug}/events/dead"),
        fleet("/customer-apps/{org_slug}/{app_slug}/events/resync"),
        fleet("/customer-apps/{org_slug}/{app_slug}/environments/{environment}/events"),
    ];
    ROLES
}

/// The deployment's master key, which seals secrets at rest and from which
/// the provenance MACs' per-org keys derive (`oxy_custom_apps_data::events::
/// provenance`, `oltp_changes::provenance`): read here and handed to them, so
/// the domain names no platform crate (domain CA7).
pub(crate) fn master_key() -> [u8; 32] {
    oxy_platform::secrets::get_encryption_key()
}

/// The auth port the event routes' authentication is handed: this process's
/// platform database and master key (`oxy_platform::ProcessPlatformDb`).
pub(crate) fn auth_platform() -> oxy_authn::ports::AuthPlatform {
    oxy_authn::ports::AuthPlatform::new(oxy_platform::ProcessPlatformDb)
}

/// This process's platform database, as `oxy-custom-apps` connects to it
/// (`oxy_custom_apps::PlatformDatabase`).
pub(crate) fn platform_database() -> oxy_custom_apps::PlatformDatabase {
    std::sync::Arc::new(oxy_platform::ProcessPlatformDb)
}

/// Who may open an app, as the event routes ask it.
pub(crate) mod custom_apps_auth {
    pub(crate) use oxy_custom_apps::authenticate::AuthOutcome;

    /// What the custom-app gate authenticates through (domain CA5): the
    /// server's enforcer and oxy-authn's authenticator over this process's
    /// platform. Each surface states it, because a surface may not import a
    /// sibling (the same construction as `oxy-api-custom-apps`' `gate_auth`
    /// and `oxy-api-custom-apps-agent`'s `custom_apps_gates`).
    fn gate_auth() -> oxy_custom_apps::gate::GateAuth {
        oxy_custom_apps::gate::GateAuth {
            authz: oxy_access::enforcer(),
            authn: oxy_authn::gate_authn::request_authenticator(
                oxy_authn::ports::AuthPlatform::new(oxy_platform::ProcessPlatformDb),
            ),
            hosts: oxy_host_dispatch::hosts::current(),
            platform: crate::platform_database(),
            mark_surface: oxy_telemetry::sentry_filter::mark_custom_app_surface,
        }
    }

    /// `oxy_custom_apps::authenticate::authenticate_and_authorize` through
    /// [`gate_auth`].
    pub(crate) async fn authenticate_and_authorize(
        headers: &axum::http::HeaderMap,
        org_slug: &str,
        app_slug: &str,
        sandbox_agent: oxy_authn::token::SandboxAgent,
    ) -> Result<AuthOutcome, axum::http::StatusCode> {
        oxy_custom_apps::authenticate::authenticate_and_authorize(
            headers,
            org_slug,
            app_slug,
            sandbox_agent,
            gate_auth(),
        )
        .await
    }
}
