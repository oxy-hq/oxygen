//! The Oxy Functions surface (custom-apps split C8, out of
//! `oxy-api-custom-apps`' `functions` group): the pipeline every invocation
//! walks, the job that runs a queued function, the read plane's result cache,
//! the failure pages, and the provider webhooks that queue a run. The V8
//! isolates (the function runtime, the decision isolate, admission) are
//! `oxy-custom-apps-isolate`'s since custom-apps functions split F4, and the
//! function host (the `ctx.*` bindings) `oxy-custom-apps-host`'s since F5: this
//! crate reaches them only through the `IsolateEngine` and
//! `FunctionHostFactory` ports.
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
//!   `oxy-api-notifications`' own writer.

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
/// The org kill switches the function and webhook doors read
/// (`pause_app_functions`, `pause_app_webhooks`).
pub(crate) mod kill_switch;
/// Inbound email for an app's `mail` function: the pure steps and the pipeline.
pub mod mail_in;
/// An app pipeline's source, as its page executor reaches it (pipelines design §5.2 step 3).
pub mod pipeline_source;
/// The provider webhooks that queue a function run (out of the `events` group
/// with custom-apps split C5-prep: they read the function's webhook contract
/// and enqueue through `FunctionRuns`, nothing of app events).
pub mod webhooks;

/// The deployment's master key, from which the read plane's etag key derives
/// (`custom_apps_functions::read_plane::etag`). The function host reads its
/// own (`oxy-custom-apps-host`, custom-apps functions split F5) for
/// `ctx.events` publish and `ctx.oltp` signing.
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
