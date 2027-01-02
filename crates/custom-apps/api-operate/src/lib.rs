//! Custom Apps operate surface: what staff read and do to an app that is
//! running. Cut out of `oxy-api-custom-apps` in custom-apps split C11b; the
//! console keeps the registry, the lifecycle and the lists.
//!
//! - The function, invocation, release and issue read-backs, Run now, the
//!   app-data browser, the org's data flow and the OLTP change-stream routes
//!   ([`console_routes`]). `oxy-server` merges them into the console routes it
//!   hands `oxy_api_custom_apps::routes`, so they sit inside the console's one
//!   guard stack (`admin::apps::guarded`) exactly where they always were.
//! - The operator log reads on the public seam ([`public_routes`]):
//!   `/customer-apps/{org}/{app}/logs`, `/errors` (with [`sourcemap`]) and the
//!   slug-keyed `/invocations`, each authenticating inline.
//!
//! Every module is gated by `environment_scope` (and `agent_scope` for a
//! sandbox agent token), which is why they travel together. The state is
//! [`OperateState`], built by `oxy-server` from `AppState` and applied inside
//! each tree (domain S1).

// The function read-back futures exceed the default type-layout query depth
// of 128, as the same code did in `oxy-api-custom-apps`.
#![recursion_limit = "256"]

/// A sandbox agent token on the verify and read-back routes: an own sandbox
/// is required, everything else is a not-found.
pub(crate) mod agent_scope;
/// A read-only browser of an app's own OLTP data, in one environment.
pub mod data;
/// The org's declared data flow: sources, pipelines, stores and apps.
pub mod data_flow;
/// The `?environment=` parameter and who may name a non-production one.
pub mod environment_scope;
/// Failed production invocations across every app in scope, in a time window.
pub mod function_failures;
pub mod function_failures_summary;
/// One function-job run read back; the promote checks poll theirs through it.
pub(crate) mod function_run;
pub mod functions;
/// The held-write read-back of one non-production invocation.
pub mod held_writes;
pub mod invocation_caller;
/// The call trace of one invocation: the console's waterfall.
pub mod invocation_calls;
/// The fences the per-invocation read-back routes share.
mod invocation_read;
/// The invocation query, its DTO, and the app-wide listing.
pub mod invocations;
/// An app's failures grouped per `(function, fingerprint)` — the pager's key.
pub mod issues;
/// The operator read side of per-app debuggability: `/logs`, `/errors` and the
/// slug-keyed `/invocations` listing, moved from `serve` (domain CA8b, 2026-12-06).
pub mod logs;
/// An app's inbound mail: its address, a test delivery and the held messages.
pub mod mail;
/// The staff routes over an app's OLTP change stream: resync, interval, sync
/// now and status.
pub mod oltp_changes;
/// An app pipeline's status reads (pipelines design §8.1).
pub mod pipeline_status;
/// What an app environment's pipelines landed in Airhouse, read back for
/// staff (pipelines design §13, phase 5).
pub mod pipeline_tables;
/// An app pipeline's run, reset, rewind and backfill routes (pipelines design §8.1).
pub mod pipelines;
/// Each function's latest recorded traces, digested: the console's app map.
pub mod recent_traces;
/// Production's releases over a window, each beside the one before it, and
/// the three environments' pointer moves.
pub mod releases;
/// Run now: a one-off run of one of the app's functions as a job.
pub mod run;
/// Run now `as=schedule`: a scheduled function run once as its schedule would.
pub mod run_as_schedule;
/// The audit row of "run now", for every credential.
mod run_audit;
pub mod schedule_health;
// Source-map resolution for `/errors`, its only caller (custom-apps split
// C7-prep; it sat in `serve` with the route that refuses to serve a map).
pub mod sourcemap;
mod state;

pub use state::OperateState;

use axum::Router;
use axum::middleware;
use axum::routing::{get, post};
use oxy_authz::Action;
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};

const FLEET: RouteRole = RouteRole::FleetOk;

const fn fleet(path: &'static str) -> RouteRoleDecl {
    RouteRoleDecl {
        method: "*",
        path,
        role: FLEET,
    }
}

/// The console routes this surface owns, paths relative to
/// `/api/customer-apps`. `state` is applied inside (domain S1). Handed by
/// `oxy-server` into `oxy_api_custom_apps::routes`' `console` argument, so
/// every route here sits under the console's guard stack: an `{org_id}` fence,
/// the refusal while acting, the app scope, `PlatformApps` and the staff door.
/// Declared by the console's `/customer-apps/{*rest}` FleetOk wildcard, as
/// before (Postgres and the build store only).
pub fn console_routes(state: OperateState) -> Router {
    let platform = state.platform.clone();
    Router::new()
        // Failed production invocations across every app in scope, by time:
        // what ties one platform bug to every app it broke.
        .route(
            "/function-failures",
            get(function_failures::list_function_failures),
        )
        // The same failures grouped by app and function, worst first.
        .route(
            "/function-failures/summary",
            get(function_failures_summary::summarize_function_failures),
        )
        // Oxy Functions management/debug surface for the AppDetail Functions
        // section: list the app's functions + config, one function's recent
        // invocation history, and a job run's status + logs. The write —
        // triggering a run — is the `runs` route below.
        // See internal-docs/customer-apps-functions.md.
        .route("/{id}/functions", get(functions::list_functions))
        .route(
            "/{id}/functions/{name}/invocations",
            get(functions::list_invocations),
        )
        .route(
            "/{id}/function-runs/{run_id}",
            get(functions::get_function_run),
        )
        // Read-back: every function's invocations for the app, filtered by
        // environment and build, and what one non-production invocation's policy
        // held instead of performing. DB reads — FleetOk.
        .route("/{id}/invocations", get(invocations::list_app_invocations))
        .route(
            "/{id}/invocations/{invocation_id}/held",
            get(held_writes::get_held_writes),
        )
        // Every ctx.* call one invocation made, as timed records (the
        // console's waterfall). A DB read, like its neighbours.
        .route(
            "/{id}/invocations/{invocation_id}/calls",
            get(invocation_calls::get_invocation_calls),
        )
        // Each function's latest recorded traces in one environment, folded to
        // what they touched: the console's app map. One bounded DB read.
        .route(
            "/{id}/recent-traces",
            get(recent_traces::list_recent_traces),
        )
        // The same failed invocations, one row per distinct failure. Derived
        // on every read, production only — a DB read like its neighbours.
        .route("/{id}/issues", get(issues::list_app_issues))
        // Production's releases over `?days=`, each with its failure rate, route
        // p95, Web Vitals per screen and migrations beside the release before it,
        // and staging's and sandboxes' moves for a caller with non-production
        // reach. Derived on every read from Postgres — FleetOk.
        .route("/{id}/releases", get(releases::list_app_releases))
        // Manually trigger a one-off background run of one of the app's Oxy
        // Functions as a job (the "run now" that isn't tied to a cron schedule).
        .route("/{id}/functions/{name}/runs", post(run::run_function_job))
        // An app's own OLTP data, read-only, in `?environment=`: its schema's
        // tables, then one page of one. Gated like the function-output tail,
        // refused under a lockdown, and audited before a result leaves.
        .route("/{id}/data/tables", get(data::list_tables))
        // One page (`?table=&limit=&offset=&order=&dir=`) of one table.
        .route("/{id}/data/rows", get(data::list_rows))
        // An app pipeline's status, run, reset, rewind and backfill in one
        // environment.
        .merge(pipelines::routes())
        // Staff only, and off a publish token's allow-list.
        .merge(oltp_changes::routes())
        // Inbound mail: its address, a test delivery and the held messages.
        .merge(mail::routes())
        .merge(data_flow_routes(&platform))
        .with_state(state)
}

/// The org's declared data flow, across its apps and Airway pipelines: the
/// admin Data flow page. `PlatformOperate` on top of the console's stack, the
/// page's gate beside Airway's, since it reads pipelines as well as apps.
/// Platform DB only — FleetOk.
fn data_flow_routes(platform: &oxy_access::PlatformDatabase) -> Router<OperateState> {
    Router::new().route(
        "/data-flow",
        get(data_flow::get_data_flow).route_layer(middleware::from_fn_with_state(
            platform.clone(),
            oxy_access::platform_cap_guard::require(Action::PlatformOperate),
        )),
    )
}

/// The operator log reads, which authenticate inline and so sit outside the
/// auth stack. Per-app debuggability — persisted Oxy Function output, and
/// browser errors with source maps applied server-side — has the same inline
/// AUTHENTICATION as its neighbours on the public seam, but a narrower
/// AUTHORIZATION: both call `require_app_admin`, because function log output is
/// what the author printed while debugging, not the app's own data that every
/// org member may already see. `state` is applied inside (domain S1).
pub fn public_routes(state: OperateState) -> Router {
    Router::new()
        .route(
            "/customer-apps/{org_slug}/{app_slug}/logs",
            get(logs::get_logs),
        )
        .route(
            "/customer-apps/{org_slug}/{app_slug}/errors",
            get(logs::get_errors),
        )
        // The app's recorded function invocations, by slug, behind the `/logs`
        // gate (app admin; non-production also needs non-production reach).
        // Metadata only — see `logs::invocations`.
        .route(
            "/customer-apps/{org_slug}/{app_slug}/invocations",
            get(logs::invocations::get_invocations),
        )
        .with_state(state)
}

/// Every route [`public_routes`] mounts, and which pod may serve it. All
/// FleetOk: ClickHouse reads plus build-store maps, which every replica has.
/// Paths are absolute: the public seam merges this crate at the `/api` root.
pub fn public_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/customer-apps/{org_slug}/{app_slug}/logs"),
        fleet("/customer-apps/{org_slug}/{app_slug}/errors"),
        fleet("/customer-apps/{org_slug}/{app_slug}/invocations"),
    ];
    ROLES
}

// Last in the file on purpose: `oxy-route-catalog`'s build script reads a file only up to
// its first `#[cfg(test)]`, and the route builders above must be in what it reads.
#[cfg(test)]
pub(crate) use oxy_surface_core::agent_fixture as custom_apps_agent_fixture;

/// Who may open an app, and the request-facing flow the log reads call.
pub(crate) mod custom_apps_auth {
    /// `oxy_custom_apps::authenticate::authenticate_and_authorize`, through
    /// [`crate::gate_auth`] (the server's enforcer for the outcome's caller,
    /// and oxy-authn's authenticator).
    pub async fn authenticate_and_authorize(
        headers: &axum::http::HeaderMap,
        org_slug: &str,
        app_slug: &str,
        sandbox_agent: oxy_authn::token::SandboxAgent,
    ) -> Result<oxy_custom_apps::authenticate::AuthOutcome, axum::http::StatusCode> {
        oxy_custom_apps::authenticate::authenticate_and_authorize(
            headers,
            org_slug,
            app_slug,
            sandbox_agent,
            crate::gate_auth(),
        )
        .await
    }
}

/// What the custom-app gate and resolver authenticate through (domain CA5):
/// the server's enforcer (`oxy_access::enforcer()`) and oxy-authn's
/// authenticator over this process's platform. A private copy per surface
/// crate (custom-apps split C11, decision D5).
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
/// (`oxy_custom_apps::PlatformDatabase`): the app-admin check's.
pub(crate) fn platform_database() -> oxy_custom_apps::PlatformDatabase {
    std::sync::Arc::new(oxy_platform::ProcessPlatformDb)
}
