//! The Oxy Functions surface (custom-apps split C8, out of
//! `oxy-api-custom-apps`' `functions` group): the function host, the pipeline
//! every invocation walks, the job that runs a queued function, the read
//! plane's result cache, the failure pages, and the provider webhooks that
//! queue a run. The V8 isolates (the function runtime, the decision isolate,
//! admission) are `oxy-custom-apps-isolate`'s since custom-apps functions split
//! F4; this crate reaches them only through the `IsolateEngine` port.
//!
//! A sibling surface of `oxy-api-custom-apps`: it names neither that crate
//! nor any other `oxy-api-custom-apps-*` surface, and none of them names it.
//! `oxy-server` composes it:
//!
//! - [`public_routes`] on the public seam, with [`public_route_roles`]: the
//!   two webhook receivers, over the [`FunctionRuns`] port the server hands in
//!   (`QueuedFunctionRuns`, this crate's one adapter);
//! - the serve route's `/fn` reaches [`custom_apps_functions::invoke_admitted`]
//!   through `oxy-server`'s `HostFunctionInvoker`; the task executor
//!   ([`app_function_executor`]), `oxy migrate`'s preflight and the read
//!   plane's sweep are wired there too;
//! - the admin console reaches the host through the ports it owns
//!   (`AppDataStores`, an `InboxWriter`; custom-apps split C8-prep), whose
//!   adapters `oxy-server` builds: the data stores over
//!   [`custom_apps_functions::oltp_connection`], the inbox over
//!   `oxy-api-notifications`' own writer;
//! - `ctx.notify` and an app's audience go through notifications'
//!   `AppNotifications` driver port, which `oxy-server` wires into the
//!   host's `HostPorts` (notifications contracts PR3).

// The function futures exceed the default type-layout query depth of 128, as
// they did in `oxy-api-custom-apps`.
#![recursion_limit = "256"]

use std::sync::Arc;

use axum::Router;
use axum::routing::post;
use oxy_custom_apps_runtime::function_runs::FunctionRuns;
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};

/// A function run a sandbox agent token queued, admitted again before it
/// starts (out of the `agent` group with domain CA3, 2026-12-02).
pub(crate) mod app_function_agent;
pub mod app_function_executor;
pub mod custom_apps_functions;
/// A function invocation's wide event and its kept log lines (out of the
/// `usage` group with custom-apps split C8-prep: the host is its one caller).
pub(crate) mod custom_apps_telemetry;
// The production `FunctionProjectContext` and `FunctionQueryExecutor` are
// `oxy-server`'s (`surface_contexts::custom_apps`, domain S3-7).
/// The org directory `ctx.org.*` reads (out of the `serve` group with
/// custom-apps split B5: the host is its one caller).
pub mod org_directory;
/// The one `app.staging.held` writer: the function host's held log, and the
/// agent piece through the `HeldLog` port (out of the `environments` group
/// with custom-apps split C6-prep).
pub mod staging_held;
/// The provider webhooks that queue a function run (out of the `events` group
/// with custom-apps split C5-prep: they read the function's webhook contract
/// and enqueue through `FunctionRuns`, nothing of app events).
pub mod webhooks;
/// The audit entries a custom app's writes and held calls are recorded as
/// (out of the `serve` group with custom-apps split B5).
pub mod write_record_audit;

/// The deployment's master key, which seals secrets at rest and from which
/// the provenance MACs' per-org keys derive (`oxy_custom_apps_data::events::
/// provenance`, `oltp_changes::provenance`): read here and handed to them, so
/// the domain names no platform crate (domain CA7). The function host is its
/// one reader (`ctx.events` publish, `ctx.oltp` signing, the read plane's
/// etags), so it sits in this group since custom-apps split C8-prep.
pub(crate) fn master_key() -> [u8; 32] {
    oxy_platform::secrets::get_encryption_key()
}

const fn fleet(path: &'static str) -> RouteRoleDecl {
    RouteRoleDecl {
        method: "*",
        path,
        role: RouteRole::FleetOk,
    }
}

/// The provider webhooks, unauthenticated by design: the sender is proven by
/// an HMAC the PLATFORM verifies against a secret the app's manifest declares,
/// before any app code runs. A function that declares no `webhook:` block is a
/// 404, so this cannot be walked to enumerate an app's functions. FleetOk: a
/// provider retrying against whichever instance it reaches has no idea which
/// one owns a workspace, and a webhook that only works on the singleton
/// silently drops events.
///
/// Merged on the public seam by `oxy-server` beside `oxy-api-custom-apps`'
/// public tree, as it always sat there (custom-apps split C8). `runs` is the
/// queue a delivery enqueues its run through, required.
pub fn public_routes(runs: Arc<dyn FunctionRuns>) -> Router {
    Router::new()
        .route(
            "/webhooks/apps/{org_slug}/{app_slug}/{function_name}",
            post(webhooks::app_function::app_function_webhook),
        )
        // The same, for a non-production environment (`staging`, `dev-<handle>`),
        // named in the path so a provider that drops a query string cannot land
        // on production — which this route never reaches. Verified with that
        // environment's own secret and no fallback; every unknown, deleting,
        // expired or build-less environment is the same 404.
        .route(
            "/webhooks/apps-env/{environment}/{org_slug}/{app_slug}/{function_name}",
            post(webhooks::app_function_env::app_function_env_webhook),
        )
        .with_state(runs)
}

/// Every route [`public_routes`] mounts, and which pod may serve it. Paths are
/// absolute: the public seam merges this crate at the `/api` root.
pub fn public_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/webhooks/apps/{org_slug}/{app_slug}/{function_name}"),
        fleet("/webhooks/apps-env/{environment}/{org_slug}/{app_slug}/{function_name}"),
    ];
    ROLES
}
