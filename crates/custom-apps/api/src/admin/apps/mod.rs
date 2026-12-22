//! Customer-apps registry — admin endpoints and types.
//!
//! One registration, one guard stack. [`router`] is every admin app handler,
//! mounted at `/api/customer-apps` by `router/global.rs` behind [`guarded`].
//! There is no other mount: `/api/admin/apps` was removed once `oxyc` called
//! `/api/customer-apps`. Customer apps are routed and
//! served entirely inside oxy (see `custom_apps_serve`); no external
//! routing infra (CloudFront/Route53) sits in the data path.
//!
//! Build-time config (project_id + branch) is served publicly via
//! `GET /apps/{id}/build-config` so that CI can fetch it without any
//! per-app repo variables.

pub mod access;
/// The AppDetail "Activity" tab's reads and the list's "last active"
/// column (from `custom_apps_activity`, custom-apps split C11 prep).
pub mod activity;
/// Whether the app is offered for other orgs to install, and its installs.
pub mod catalog;
/// The staff Catalog page: built-in apps, their installs and stores (§2.6).
pub mod catalog_console;
mod dto;
pub mod fleet_health;
pub mod function_hold_reconcile;
pub mod functions_access;
pub mod handlers;
/// The list rows' `availability` field: the per-app availability reading, in one read.
pub mod list_availability;
pub mod llm_usage;
mod ops;
/// The org's functions kill switch as the queue holds it: one row per app of a
/// stopped org, kept by a reconcile.
pub mod org_function_hold;
/// Which promote checks hold the app's promote to production.
pub mod promotion_checks;
/// The app's four-eyes rule: who may promote its builds.
pub mod promotion_rule;
/// `GET /{id}/publishes`: every publish attempt, failed ones included, with
/// its stage timings.
pub mod publishes;
mod registry;
pub mod storage;
pub mod templates;
/// One answer to "is this app OK?" on the list rows and launcher summaries.
pub mod verdict;

use axum::Router;
use axum::middleware;
use axum::routing::{get, post, put};

use oxy_access::PlatformDatabase;
use oxy_access::app_scope_guard;
use oxy_access::assume::block_admin_while_acting;
use oxy_access::oxy_owner_or_app_admin_guard::oxy_owner_or_app_admin_guard_middleware;
use oxy_access::platform_cap_guard;
use oxy_authz::Action;

use crate::CustomAppsState;

/// The one guard stack of the custom-app admin surface, innermost first:
///
/// 0. `admin_scope::fence_path_ids` — an `{org_id}` / `{workspace_id}` outside the
///    grant answers 404, as on the `/admin` console.
/// 1. `block_admin_while_acting` — refused while a staff operator is acting as
///    a tenant; you cannot wield staff powers and wear a customer's identity.
/// 2. `app_scope_guard::enforce_app_scope` — which apps this grant may touch,
///    read from the matched `{id}`.
/// 3. `Action::PlatformApps` — the capability the lifecycle IS (`Cap::ManageApps`),
///    so an App Operator who is not a Global Owner reaches it.
/// 4. `oxy_owner_or_app_admin_guard_middleware` — owner OR app admin, not
///    admin-only: a Global Owner who is not also in `app_admins` must not be
///    locked out of a surface the junior role runs.
///
/// Applies to the routes registered BEFORE it (axum's `.layer` rule): a route that
/// must stay outside the stack (`/customer-apps/publish`, which decides its own
/// authorization inside `publish()`) is added after.
///
/// Every layer reads the platform database through `platform`, the port the
/// stack is mounted with.
pub fn guarded<S>(routes: Router<S>, platform: &PlatformDatabase) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    routes
        // An `{org_id}` outside the grant (`storage/meter/{org_id}`) is a 404 before the
        // handler, from the reach the door recorded (`AdminScope`).
        .layer(middleware::from_fn_with_state(
            platform.clone(),
            oxy_access::staff::admin_scope::fence_path_ids,
        ))
        .layer(middleware::from_fn_with_state(
            platform.clone(),
            block_admin_while_acting,
        ))
        .layer(middleware::from_fn_with_state(
            platform.clone(),
            app_scope_guard::enforce_app_scope,
        ))
        .layer(middleware::from_fn_with_state(
            platform.clone(),
            platform_cap_guard::require(Action::PlatformApps),
        ))
        .layer(middleware::from_fn_with_state(
            platform.clone(),
            oxy_owner_or_app_admin_guard_middleware,
        ))
}

/// Every admin app handler, paths relative to `/api/customer-apps`.
pub(crate) fn router() -> Router<CustomAppsState> {
    core_routes()
        .merge(console_routes())
        .merge(checks_routes())
        .merge(catalog::routes())
        .merge(catalog_console::routes())
        .merge(registry::routes())
}

/// The registry, publish, access, builds and storage routes. The function,
/// invocation, release and issue read-backs, Run now, the app-data browser,
/// the data flow and the OLTP change stream are `oxy-api-custom-apps-operate`'s
/// since custom-apps split C11b, handed into [`crate::routes`] as `console`
/// and merged under the same guard stack.
fn core_routes() -> Router<CustomAppsState> {
    Router::new()
        // The list wraps `handlers::list_apps` to add each row's `verdict`.
        .route(
            "/",
            post(handlers::create_app).get(verdict::list_apps_with_verdict),
        )
        // Fleet health — every published app and whether it is working. On the
        // app-admin surface because an App Operator ships these apps and "which of
        // mine are broken" is their question; scope still filters the rows.
        //
        // `fleet-health`, NOT `/health`: `public.rs` owns `/customer-apps/health`
        // for ONE published app's external liveness, resolved from the `Host` on a
        // custom-app subdomain, and outside monitors poll it. That tree is merged
        // into this one in `entry::api_router`, so the two names must differ or the
        // whole router panics at construction (#3207 shipped exactly that).
        .route("/fleet-health", get(fleet_health::get_fleet_health))
        .route(
            "/{id}",
            get(handlers::get_app)
                .patch(handlers::update_app)
                .delete(handlers::delete_app),
        )
        .route(
            "/{id}/publish",
            post(handlers::publish_app).delete(handlers::unpublish_app),
        )
        .route(
            "/{id}/promotion-rule",
            axum::routing::put(promotion_rule::set_promotion_rule),
        )
        // What the app's functions asked of the workspace's model, by day, and
        // the switch that pauses it. Postgres alone — FleetOk.
        .route("/{id}/llm-usage", get(llm_usage::get_llm_usage))
        .route(
            "/{id}/llm-access",
            axum::routing::put(llm_usage::set_llm_access),
        )
        // The switch that stops the app's functions and its webhook intake
        // (G3), the per-app twin of the org's kill switch. Postgres alone —
        // FleetOk.
        .route(
            "/{id}/functions-access",
            get(functions_access::get_functions_access).put(functions_access::set_functions_access),
        )
        // One function's pause (scope, reason, until), keyed by name so it
        // survives a promote or a rollback. Same refusals; FleetOk.
        .route(
            "/{id}/functions-access/{function}",
            put(functions_access::set_function_access),
        )
        // Who may open the app. Staff-gated twin of the org's own
        // `/organizations/{id}/apps/{id}/access` — the org route needs an
        // assume-role session, which `block_admin_while_acting` makes mutually
        // exclusive with standing in this console. Same service, different gate.
        // These four list people, so a publish token's read grant excludes them
        // (`app_publish_token_scope::is_allowed`).
        .route(
            "/{id}/access",
            get(access::get_app_access).put(access::set_app_access),
        )
        .route("/{id}/audience", get(access::get_app_audience))
        .route("/{id}/teams", get(access::list_app_org_teams))
        // Customer-owned hostnames the app's production is also served at: add
        // one, prove it by DNS, remove it. Postgres plus one DNS-over-HTTPS read
        // per verify — FleetOk with the nest.
        .route(
            "/{id}/domains",
            get(crate::custom_domains_admin::list_domains)
                .post(crate::custom_domains_admin::add_domain),
        )
        .route(
            "/{id}/domains/{domain_id}",
            axum::routing::delete(crate::custom_domains_admin::remove_domain),
        )
        .route(
            "/{id}/domains/{domain_id}/verify",
            post(crate::custom_domains_admin::verify_domain),
        )
        .route("/{id}/members", get(access::list_app_org_members))
    // "Test notifications" (`/{id}/notification-kinds`,
    // `/{id}/notification-test`) is `oxy-api-notifications`'
    // (`console_test`), handed in by `oxy-server` with the console routes
    // in [`crate::routes`] and merged under the same guard stack.
}

/// The promote checks' console route here: the app's gate settings. One
/// build's checks, their next attempt, a kept file and the seen mark are the
/// build-checks piece's, and the runner's routes sit outside this tree's
/// guard stack (both mounted by `crate::routes`).
fn checks_routes() -> Router<CustomAppsState> {
    Router::new()
        // The promote checks gate's settings for the app
        // (`custom_apps_build_checks::settings`): one row write and an audit
        // row — FleetOk with the nest. The handler also refuses a sandbox
        // agent token and a publish token.
        .route(
            "/{id}/promotion-checks",
            axum::routing::put(promotion_checks::set_promotion_checks),
        )
    // One build's promote checks, their next attempt, a kept file and the
    // seen mark are `oxy-api-custom-apps-build-checks`' (domain CA3),
    // merged under the same stack by `crate::routes`.
}

/// What only `/api/customer-apps` serves: the console's lifecycle, batch and
/// storage routes.
fn console_routes() -> Router<CustomAppsState> {
    Router::new()
        // New-pipeline build lifecycle: list versioned builds and roll the
        // published channel back to any retained one. Pointer moves only —
        // bytes already live in S3.
        .route("/{id}/builds", get(handlers::list_builds))
        // Every publish attempt beside the builds that landed: failed ones
        // with their stage and error, each with its stage timings.
        .route("/{id}/publishes", get(publishes::list_publishes))
        .route("/{id}/rollback", post(handlers::rollback_app))
        // Batch mutations for the admin apps table: publish / unpublish / delete
        // many apps in one request. POST even for delete, since the id set travels
        // in the body. Each is best-effort per-id (see `BatchResponse`); `batch`
        // is a static segment so it never collides with `/{id}`.
        .route("/batch/publish", post(handlers::batch_publish_apps))
        .route(
            "/batch/promote-latest",
            post(handlers::batch_promote_latest_apps),
        )
        .route("/batch/unpublish", post(handlers::batch_unpublish_apps))
        .route("/batch/delete", post(handlers::batch_delete_apps))
        // Template gallery for the Create-new dialog. No screenshot route yet —
        // re-add when the first PNG ships (see templates.rs module docstring).
        .route("/templates", get(templates::list_templates))
        // ── Custom-app storage (see the asset-lifecycle design doc) ──
        // Fleet view: every measured app ranked by size / 7d growth / untagged
        // bytes. Reads the `app_storage_usage` rollup, never S3 — ranking the fleet
        // cannot mean walking every silo per request.
        .route("/storage", get(storage::fleet))
        // Force a re-measure. Without this the fleet view's staleness is visible
        // but unactionable.
        .route("/storage/sweep", post(storage::sweep_now))
        // Daily totals for the usage-over-time chart. Fleet-wide by default;
        // `?appId=` narrows it to one app.
        .route("/storage/history", get(storage::history))
        // Month-to-date GB-month for one org (time-weighted).
        .route("/storage/meter/{org_id}", get(storage::org_meter))
        // Per-app browser: reads S3 live via `list()`, because the rollup holds no
        // per-object rows and an operator investigating now needs current truth,
        // not a number a sweep old.
        .route("/{id}/storage/objects", get(storage::browse))
        .route("/{id}/storage/delete", post(storage::delete_objects))
}
