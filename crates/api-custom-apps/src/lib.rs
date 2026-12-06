//! Custom Apps HTTP surface: everything the custom-app vertical serves, runs and
//! administers. It is one crate so that V8, `sourcemap` and `brotli` link into
//! this crate and the one binary that composes it, not into `oxy-app` and every
//! one of its test binaries.
//!
//! - [`serve`], [`client`], [`beacon`], [`html_cache`], [`sourcemap`]: the
//!   `/customer-apps/{*path}` route that serves a published bundle (and
//!   dispatches `POST …/fn/<name>` to the function runtime), the service worker
//!   and client runtime it injects, and the browser beacon it answers for.
//! - [`health`], [`logs`]: `/customer-apps/{org}/{app}/health`, `/logs`, `/errors`.
//! - [`custom_apps_functions`]: the Oxy Functions host, the V8 runtime, the host
//!   ops and their policy; [`webhooks`] and [`app_function_executor`] run them
//!   from a provider's call or the task queue.
//! - [`custom_apps_publish`] (+ `_form`, `_oidc`, `_audit`, `_refusal`, `_attempts`),
//!   [`custom_apps_promote`], [`custom_apps_sandboxes`], [`custom_apps_secrets`],
//!   [`custom_apps_migrations`], [`custom_apps_nonproduction`],
//!   [`custom_apps_env_schedules`], [`custom_apps_tail`]: the lifecycle.
//! - [`admin`]: the staff console, `/api/customer-apps`, behind
//!   [`admin::apps::guarded`], and the CI publish tokens,
//!   `/api/admin/app-publish-tokens`, on the admin seam ([`admin_sections`]).
//! - [`custom_apps_activity`], [`custom_apps_shell_context`],
//!   [`availability`] (the reading the list rows carry),
//!   [`custom_apps_debug`], [`workspace_custom_apps`], [`me_apps`]: the reads
//!   a bundle and the launcher make.
//!
//! What this crate takes from lower crates is in `oxy-custom-apps` (the serve
//! resolver, the gate, the build store and its byte cache, the manifest, storage,
//! the usage queue) and `oxy-surface-core` (the agent-token body, the function seam
//! traits, the admin and seam types), `oxy-workspace-runtime`, `oxy-compile-runtime`
//! and `oxy-previews` (the semantic boundary, the metric-tree executor, the
//! queued-run machinery, the preview queue). It takes nothing from `oxy-app`
//! (decompose SD, 2026-11-24): the demo seed hands what it knows into
//! [`seed::example_apps`]'s callbacks (`DemoSeedFacts`) instead of being
//! reached, and the seed and the test router helpers are `oxy-server`'s, a
//! dev-dependency. The sandbox serve-tree fence (`serve_tree_refuses`) is
//! `oxy_custom_apps::sandbox_reach`.
//!
//! Mounted by the `oxy-server` composition root through these seams. The four
//! trees ([`routes`], [`workspace_routes`], [`public_routes`] and
//! [`admin_sections`]) are concrete over [`CustomAppsState`] (domain S1), which
//! `oxy-server`'s state seams build from `AppState` and apply here:
//!
//! - [`routes`] on `SurfaceSeams::api` (authenticated, cloud only), with
//!   [`route_roles`];
//! - [`workspace_routes`] on `SurfaceSeams::workspace`, with
//!   [`workspace_route_roles`];
//! - [`public_routes`] on `SurfaceSeams::public`, merged beside oxy-app's
//!   `build_public_routes` with **no** auth layer. Each handler authenticates
//!   inline (a session cookie, a bearer token, or an HMAC), and does so before it
//!   looks the app up, so an anonymous caller cannot tell whether an app exists;
//! - [`serve::serve_dispatch`] on the top-level `/customer-apps/{*path}` route
//!   `oxy-server`'s `serve` builds over its driver ports (its layers and its
//!   required [`serve::ServeState`] are built by the composition root), with [`serve::serve_dispatch_roles`] as `SurfaceSeams::outer_decls`;
//! - [`admin_sections`] on `SurfaceSeams::admin`, inside `/api/admin`;
//! - the task executors, background jobs, [`function_runtime`], the `oxy migrate`
//!   report and the demo seed's half, which `oxy-server`'s `custom_apps_seams`
//!   builds from the items below.

// The serve route's chained cache, store and function futures exceed the default
// type-layout query depth of 128, as the same code did in `oxy-app`.
#![recursion_limit = "256"]

pub mod admin;
mod environments;
mod events;
mod functions;
mod oltp;
mod publish;
pub mod serve;
mod state;
pub mod usage;

pub use state::CustomAppsState;
pub use usage::telemetry as custom_apps_telemetry;
pub use usage::{availability, open_builds};

// Every grouped module at the root, where its paths have always been.
pub use admin::{
    appearance, catalog_installs, custom_app_template, custom_apps_activity, custom_apps_debug,
    custom_apps_gates, custom_apps_scaffold, custom_apps_shell_context, custom_apps_usage_backfill,
    custom_apps_usage_purge, custom_domains_admin, home_widgets, logs, me_apps, seed, seed_apps,
    seed_fixture, seed_storage, workspace_custom_apps,
};
// The agent ask, its run stream, the automation run, the bundle's thread
// history and the data plane's query twins are `oxy-api-custom-apps-agent`'s
// since domain CA3 (2026-12-02), a sibling `oxy-server` mounts; the three
// sandbox-agent-token modules that sat in the same group stayed, with the
// groups that use them.
pub use admin::custom_apps_agent_refusal;
// The promote checks (`custom_apps_build_checks`) are
// `oxy-api-custom-apps-build-checks`' since domain CA3 (2026-12-02): their
// producer sank into `oxy-custom-apps` (`build_checks::queue`), and their
// routes arrive in [`routes`] as [`BuildCheckRoutes`].
pub use environments::{
    custom_apps_env_branch, custom_apps_env_schedules, custom_apps_nonproduction,
    custom_apps_sandboxes, custom_apps_staging_held, staging_held,
};
pub use events::{app_events, webhooks};
pub(crate) use functions::app_function_agent;
pub use functions::{
    app_function_executor, custom_apps_functions, function_runtime, org_directory,
    write_record_audit,
};
pub use oltp::{custom_apps_migrations, oltp_changes};
pub use publish::custom_apps_agent_built;
pub use publish::custom_apps_agent_draft;
pub(crate) use publish::custom_apps_agent_publish;
pub(crate) use publish::custom_apps_publish_audit;
pub use publish::{
    app_lifecycle, custom_apps_build_history, custom_apps_console_moves, custom_apps_promote,
    custom_apps_publish, custom_apps_publish_form, custom_apps_publish_oidc,
    custom_apps_publish_refusal, custom_apps_sandbox_publish, custom_apps_secrets,
    custom_apps_seed_moves,
};
pub use serve::{beacon, client, custom_apps_tail, custom_domains, health, html_cache, sourcemap};

// ── the names the moved modules reach their neighbours by ─────────────────────
//
// The modules above came out of `oxy-app`'s `server::api`, where every
// `custom_apps_*` module and the lowered ones' aliases sat side by side in
// `api/mod.rs`, and a module reached a sibling as `super::custom_apps_x`. They
// sit at this crate's root now, so the same paths resolve here, to the same
// code: the aliases below are `api/mod.rs`'s, pointing at the crates the
// modules were lowered into (`oxy-custom-apps`, `oxy-surface-core`).
pub use oxy_custom_apps::asset_manifest as custom_apps_asset_manifest;
pub use oxy_custom_apps::build_state as custom_apps_build_state;
pub use oxy_custom_apps::build_store as custom_apps_build_store;
pub use oxy_custom_apps::cache as custom_apps_cache;
pub use oxy_custom_apps::call_trace as custom_apps_call_trace;
pub use oxy_custom_apps::call_trace_store as custom_apps_call_trace_store;
pub use oxy_custom_apps::env_resolve as custom_apps_env_resolve;
pub use oxy_custom_apps::environments as custom_apps_environments;
pub use oxy_custom_apps::manifest as custom_apps_manifest;
pub use oxy_custom_apps::non_production as custom_apps_non_production;
pub use oxy_custom_apps::precompress as custom_apps_precompress;
pub use oxy_custom_apps::publish_authz as custom_apps_publish_authz;
pub use oxy_custom_apps::sandbox_instance as custom_apps_sandbox_instance;
pub use oxy_custom_apps::source as custom_apps_source;
pub use oxy_custom_apps::storage as custom_apps_storage;
pub use oxy_custom_apps::sync as custom_apps_sync;
pub use oxy_custom_apps::tracking as custom_apps_tracking;
pub use oxy_custom_apps::updates as custom_apps_updates;
pub use oxy_custom_apps::usage_airhouse as custom_apps_usage_airhouse;
pub use oxy_surface_core::agent_body as custom_apps_agent_body;
pub use serve::bundle_cache as custom_apps_bundle_cache;
/// The usage rows' bounded queue (`oxy_custom_apps::usage_queue`), with its
/// test flush hook over this process's platform database.
pub mod custom_apps_usage_queue {
    pub use crate::usage::auth_view_roles::AuthViewRoles;
    pub use oxy_custom_apps::usage_queue::*;

    /// `oxy_custom_apps::usage_queue::flush` over this process's platform
    /// database (domain CA7) and production's usage sink, the workspace's
    /// Airhouse (domain CA8). Shadows the glob.
    pub async fn flush() -> usize {
        let sink: std::sync::Arc<dyn oxy_custom_apps::usage_airhouse::UsageSink> =
            std::sync::Arc::new(crate::usage::airhouse_usage_sink::AirhouseUsageSink::default());
        flush_with(&sink).await
    }

    /// [`flush`] through `sink`: a test's fake Airhouse.
    pub async fn flush_with(
        sink: &std::sync::Arc<dyn oxy_custom_apps::usage_airhouse::UsageSink>,
    ) -> usize {
        let platform: oxy_custom_apps::PlatformDatabase =
            std::sync::Arc::new(oxy_platform::ProcessPlatformDb);
        oxy_custom_apps::usage_queue::flush(&platform, (sink, &AuthViewRoles)).await
    }
}
pub use oxy_custom_apps::usage_reads as custom_apps_usage_reads;

/// A sandbox agent token on the custom-app serving paths: the admission rules
/// (`oxy_custom_apps::agent`) and the usage count that wraps `/fn` and `/logs`.
pub mod custom_apps_agent {
    pub use crate::usage::usage_probe::UsageProbe;
    pub use oxy_custom_apps::agent::*;
    pub use oxy_custom_apps::usage_probe::seen;
}

/// Who may open an app, and the request-facing flow every handler calls.
pub mod custom_apps_auth {
    pub use oxy_custom_apps::auth::*;
    pub use oxy_custom_apps::authenticate::*;

    /// `oxy_custom_apps::authenticate::authenticate_and_authorize`, through
    /// [`crate::gate_auth`] (the server's enforcer for the outcome's caller,
    /// and oxy-authn's authenticator). Shadows the glob.
    pub async fn authenticate_and_authorize(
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
            crate::gate_auth(),
        )
        .await
    }
}

/// A staging build's semantic pin and the request that names one. The two
/// checks over the compile crate's pin rule, a publish's requested pin and a
/// revision's pinnability, are this surface's since domain CA4: the publish is
/// their one caller, and they read `oxy-compile`'s validity cache, which the
/// domain does not depend on.
pub mod custom_apps_staging_pin {
    pub use oxy_compile::servability::PinRefusal;
    use oxy_compile::servability::check_revision;
    pub use oxy_custom_apps::staging_pin::request;
    pub use oxy_custom_apps::staging_pin::request::{APP_HEADER, staging_pin_for_data_request};
    pub use oxy_custom_apps::staging_pin::{
        EnvironmentPin, PinNotReady, SemanticPinNotice, effective_pin, environment_pin, pin_drift,
        pinned_revision_for,
    };
    pub use oxy_shared::pin_scope::{cache_partition, current_staging_pin, with_staging_pin};
    use sea_orm::{DatabaseConnection, EntityTrait};
    use uuid::Uuid;

    /// [`oxy_compile::servability::check_pinnable`] over this binary's config
    /// type, the non-generic form this module has always exported (depth G2d).
    /// It reads the one validity cache `oxy_config_loader::config::servability`'s wrappers
    /// read, since the cache is keyed by the config type and both name
    /// `oxy_config::model::Config`.
    pub async fn check_pinnable(
        db: &DatabaseConnection,
        workspace_id: Uuid,
        revision_id: Uuid,
    ) -> Result<entity::revisions::Model, PinRefusal> {
        oxy_compile::servability::check_pinnable::<oxy_config::model::Config>(
            db,
            workspace_id,
            revision_id,
        )
        .await
    }

    /// Check a publish's requested pin: never with promote, and the revision must
    /// be a `ready` `staging`/`main` revision of the app's own workspace.
    pub async fn validate_pin_for_publish(
        db: &DatabaseConnection,
        project_id: Uuid,
        revision_id: Uuid,
        promote: bool,
    ) -> Result<(), PinRefusal> {
        if promote {
            return Err(PinRefusal::WithPromote);
        }
        let rev = entity::revisions::Entity::find_by_id(revision_id)
            .one(db)
            .await
            .map_err(|e| PinRefusal::Db(e.to_string()))?
            .ok_or(PinRefusal::NotFound(revision_id))?;
        check_revision(&rev, project_id)
    }
}

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, post, put};
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};

const FLEET: RouteRole = RouteRole::FleetOk;

const fn fleet(path: &'static str) -> RouteRoleDecl {
    RouteRoleDecl {
        method: "*",
        path,
        role: FLEET,
    }
}

/// The authenticated routes: the staff console at `/customer-apps`, the caller's
/// own app list and the launcher.
///
/// Merged into the protected tree before the auth stack is applied
/// (`SurfaceSeams::api`, cloud mode only — local mode never mounts the global
/// tree these were part of), so they inherit it exactly as they did in `oxy-app`.
///
/// The custom-app admin surface, and the ONE registration of the admin app
/// handlers: [`admin::apps::router`] (create / list / get / update / delete,
/// publish, functions, read-back, issues, access, builds, rollback, batch,
/// templates, storage) plus the sibling modules' routes below, all behind the
/// single [`admin::apps::guarded`] stack. Gated by `PlatformApps`, not by
/// OXY_OWNER, so an App Operator can run the lifecycle without org or billing
/// access.
///
/// `state` is applied inside (domain S1); its platform database port is the
/// one every guard here is mounted with. `checks` are the promote checks'
/// routes, mounted inside this nest where they always were (domain CA3): see
/// [`BuildCheckRoutes`].
pub fn routes(state: CustomAppsState, checks: BuildCheckRoutes) -> Router {
    let platform = &state.platform.clone();
    Router::new()
        .merge(org_home_routes(platform))
        .route("/apps/mine", get(admin::apps::handlers::list_my_apps))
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
        .nest(
            "/customer-apps",
            admin::apps::guarded(
                admin::apps::router(platform)
                    .merge(activity_routes())
                    // The promote checks' console routes: one build's checks,
                    // their next attempt, a kept file and the seen mark
                    // (`oxy_api_custom_apps_build_checks::console_routes`),
                    // under this stack like the rest of the console.
                    .merge(checks.console)
                    // What the caller's own staging requests held, newest first —
                    // the console's staging banner. 404 unless oxy-authz lets the
                    // caller open the app's staging. See `custom_apps_staging_held`.
                    .route(
                        "/{id}/staging/held",
                        get(custom_apps_staging_held::list_held),
                    )
                    // Org / project browser: every workspace that granted Oxy
                    // access, flattened with its org + grant metadata. See
                    // `admin::oxy_access`.
                    .route("/oxy-access", get(admin::oxy_access::list_grants))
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
                    // Promote and rollback (`custom_apps_promote`; environments
                    // design §5.5a): a sandbox's build to staging, staging's to
                    // production, and either of those two back. Postgres, the
                    // object store and the apps' migration connections — no working
                    // copy, so FleetOk with the nest; production's migrations run
                    // inside the request, as a promoting publish's do. Registered
                    // above the four layers so all of them cover it; each handler
                    // also refuses a sandbox agent token and a publish token.
                    // `{name}` is the environment that moves — the contract's
                    // `{to}` for a promote.
                    .route(
                        "/{id}/environments/{name}/promote",
                        post(custom_apps_promote::handlers::promote),
                    )
                    .route(
                        "/{id}/environments/{name}/rollback",
                        post(custom_apps_promote::handlers::rollback),
                    )
                    // Live tail of one environment's function invocations (SSE) —
                    // see `custom_apps_tail`. FleetOk with the nest: producers
                    // `NOTIFY` and every replica `LISTEN`s, so any replica holds
                    // the stream whichever process runs the function. Under the
                    // four layers, like the routes above; the handler then asks
                    // production for an app admin and every other environment for
                    // `Action::AppNonProduction`.
                    .route(
                        "/{id}/environments/{name}/tail",
                        get(custom_apps_tail::handler::tail),
                    )
                    // The email and notifications an environment captured
                    // instead of sending (its messages plane's `capture`),
                    // newest first: objects of its own storage silo, read
                    // from the object store. FleetOk with the nest, and the
                    // tail's door: `custom_apps_sandboxes::outbox`.
                    .route(
                        "/{id}/environments/{name}/outbox",
                        get(custom_apps_sandboxes::outbox::list),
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
                    // Trusted-publishing config: register / list / remove the GitHub
                    // workflows allowed to OIDC-publish this app. See
                    // `custom_apps_publish_oidc`.
                    .route(
                        "/{id}/publishers",
                        get(custom_apps_publish_oidc::list_publishers)
                            .post(custom_apps_publish_oidc::register_publisher),
                    )
                    .route(
                        "/{id}/publishers/{publisher_id}",
                        delete(custom_apps_publish_oidc::delete_publisher),
                    ),
                platform,
            )
            // Everything ABOVE is the interactive customer-apps admin surface; the
            // stack it sits behind (`admin::apps::guarded`) covers the routes
            // registered before it and NOT `/publish` below.
            // One-way publish entry point: CI (or local `oxyc publish`) uploads
            // a built bundle tarball. Registered AFTER both layers above, so
            // it is neither app-admin-gated nor blocked-while-acting:
            //   * NOT app-admin-gated — authorization is decided INSIDE
            //     `publish()` by the three gates (org officer, or a partner
            //     with manage_apps + assignment + the client's consent, or
            //     staff-unless-locked). Gating the route to app_admins would
            //     have made partner publish impossible.
            //   * NOT blocked-while-acting — it is also the CI endpoint reached
            //     by a publish token; blocking it would 403 a CI job merely
            //     because the token's minter has a browser assume-session open.
            // It remains behind the outer auth + `app_publish_token_scope`
            // layers, so it is always authenticated. Raised body limit —
            // bundles are a few MB, over axum's 2 MB default.
            .route(
                "/publish",
                post(custom_apps_publish::publish_handler)
                    .layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
            )
            // The promote checks' five runner routes
            // (`oxy_api_custom_apps_build_checks::runner`: claim, functions/settle,
            // stylesheets, report, and a file of the attempt's evidence).
            // Also registered AFTER the layers above: their caller is the
            // platform checker's service token, which holds no console
            // standing (`Action::PlatformApps` refuses it, and rightly). Each
            // handler decides for itself, through oxy-authz: the checker on
            // the environment the attempt names (`Action::AppCheck` on
            // staging, `Action::AppCheckProduction` on production) or a
            // caller with non-production reach; a publish token and a sandbox
            // agent token are refused. Postgres, the build store and queued
            // tasks — FleetOk.
            .merge(checks.runner),
        )
        .with_state(state)
}

/// The org's home layout (`home_widgets::layout_routes`): behind
/// `org_middleware` alone, so it is layered on its own router, not on the
/// flat routes beside it in [`routes`].
fn org_home_routes(platform: &oxy_access::PlatformDatabase) -> Router<CustomAppsState> {
    Router::new()
        .nest("/orgs/{org_id}/home", home_widgets::layout_routes::router())
        .layer(axum::middleware::from_fn_with_state(
            platform.clone(),
            oxy_access::org_context::org_middleware,
        ))
}

/// The promote checks' routes (`oxy-api-custom-apps-build-checks`, a sibling
/// this crate does not name), built by `oxy-server` and handed to [`routes`],
/// which mounts them in the `/customer-apps` nest where they have always
/// been. Both are required: a tree without them has no promote checks. Each
/// has its own state applied inside the piece (domain S1) and is lifted into
/// this tree's state ([`CustomAppsState`]) by `oxy-server`.
pub struct BuildCheckRoutes {
    /// The console's four, merged before the nest's guard stack
    /// ([`admin::apps::guarded`]), so all four layers cover them.
    pub console: Router<CustomAppsState>,
    /// The runner's five, merged after it: their caller is the platform
    /// checker's service token, and each handler decides through oxy-authz.
    pub runner: Router<CustomAppsState>,
}

/// The AppDetail "Activity" tab's reads, under [`routes`]' guard stack.
fn activity_routes() -> Router<CustomAppsState> {
    Router::new()
        // Activity (usage tracking) — see `custom_apps_activity`.
        // Reads usage through `oxy_custom_apps::usage_reads` to
        // power the AppDetail "Activity" tab.
        .route(
            "/{id}/activity/summary",
            get(custom_apps_activity::get_summary),
        )
        .route(
            "/{id}/activity/visitors",
            get(custom_apps_activity::get_visitors),
        )
        .route(
            "/{id}/activity/events",
            get(custom_apps_activity::get_events),
        )
}

/// What [`routes`] declares about pod placement: all FleetOk (registry rows plus
/// S3 bundles, a queued teardown, Postgres reads — no working copy). Relative to
/// the tree the seam merges into; the router adds the `/api` prefix.
pub fn route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/apps/mine"),
        fleet("/me/apps"),
        fleet("/me/appearance"),
        fleet("/home/widgets"),
        fleet("/home/preferences"),
        fleet("/home/widgets/{app_id}/{widget}/actions/{action}"),
        fleet("/orgs/{org_id}/home"),
        fleet("/orgs/{org_id}/home/layout"),
        fleet("/customer-apps/{*rest}"),
        fleet("/customer-apps"),
    ];
    ROLES
}

/// The workspace-scoped routes: the workspace's own app list, creating an app
/// secret from the tenant side (`apps/<app_id>/<KEY>`), and sharing a workspace
/// secret with apps (`custom_apps_secrets::workspace_shared`).
///
/// POST only for the secret: list / reveal / rotate / delete already work on the
/// project-secrets routes, which address a row by id and so never hit the name
/// validator that rejects the `/`. Same handler as the staff
/// `/customer-apps/{id}/secrets` mount, with a `WorkspaceAdmin` guard and a check
/// that the app belongs to the workspace in the path. Postgres only, so FleetOk.
/// `state` is applied inside (domain S1).
pub fn workspace_routes(state: CustomAppsState) -> Router {
    Router::new()
        .route("/custom-apps", get(workspace_custom_apps::list_custom_apps))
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

/// What [`workspace_routes`] declares, relative to the `/{workspace_id}` nest.
pub fn workspace_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/custom-apps"),
        fleet("/custom-apps/{app_id}/secrets"),
        fleet("/shared-secrets"),
        fleet("/shared-secrets/{secret_id}"),
    ];
    ROLES
}

/// The routes that authenticate inline (or by an HMAC) and so sit outside the
/// auth stack.
///
/// External liveness for ONE published custom app is in the public router
/// because it authenticates inline (session cookie or bearer token) like its
/// neighbours — and the token is mandatory: auth runs before the app lookup so
/// an unauthenticated caller gets 401 whether or not the app exists, which is
/// what keeps this from becoming an app-enumeration oracle. Two forms:
/// slug-explicit (pollable from the admin host, one monitor for every app) and
/// Host-resolved (`/customer-apps/health` on an `<org>--<slug>.customer-apps.<zone>`
/// subdomain, where `/api/*` is the only prefix the subdomain rewrite passes
/// through). NOT a k8s probe — see the [`health`] module docs.
///
/// Per-app debuggability — persisted Oxy Function output, and browser errors
/// with source maps applied server-side — has the same inline AUTHENTICATION as
/// its neighbours, but a narrower AUTHORIZATION: both call `require_app_admin`,
/// because function log output is what the author printed while debugging, not
/// the app's own data that every org member may already see.
///
/// The webhooks are unauthenticated by design — the sender is proven by an HMAC
/// the PLATFORM verifies against a secret the app's manifest declares, before
/// any app code runs. A function that declares no `webhook:` block is a 404, so
/// this cannot be walked to enumerate an app's functions. FleetOk: a provider
/// retrying against whichever instance it reaches has no idea which one owns a
/// workspace, and a webhook that only works on the singleton silently drops
/// events.
///
/// The one-shot ask, which needs the driver ports, left with the rest of the
/// data plane for `oxy-api-custom-apps-agent` (domain CA3, 2026-12-02), so this
/// tree takes none: `oxy-server` merges it on the public seam directly again.
/// `state` is applied inside (domain S1).
pub fn public_routes(state: CustomAppsState) -> Router {
    Router::new()
        .route(
            "/customer-apps/{org_slug}/{app_slug}/health",
            get(health::get_health),
        )
        .route("/customer-apps/health", get(health::get_health_for_host))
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
        // Trusted-publishing OIDC exchange — unauthenticated by construction: the
        // GitHub Actions OIDC JWT in the Authorization header IS the credential.
        // Returns a short-lived, app-scoped publish token.
        // Custom domains: the sign-in handoff (authorize on the product host,
        // session on the custom domain — each checks which host it is on) and
        // the TLS edge's "may I issue for this name?". Each is a browser
        // navigation or an edge probe that authenticates inline or not at all;
        // all Postgres reads behind the resolver cache, so FleetOk.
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
        .route(
            "/customer-apps/publish/oidc-exchange",
            post(custom_apps_publish_oidc::oidc_exchange_handler),
        )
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
        // Public build-config endpoint — no auth required. CI reads this at
        // build time so no per-app env vars need to live in customer-apps repo.
        .route(
            "/apps/{org_slug}/{app_slug}/build-config",
            get(admin::apps::handlers::get_build_config),
        )
        // Public: resolve a workspace's org slug so `oxyc publish --project <id>`
        // can bake the /customer-apps/<org>/<app>/ base path without a hardcoded
        // orgSlug (same rationale as build-config — ids/slugs aren't secrets).
        .route(
            "/org-for-project/{project_id}",
            get(admin::apps::handlers::get_org_for_project),
        )
        // Diagnostic snapshot for admins — what the server sees about this app +
        // its manifest. Same cookie-auth + org-membership gate; human inspection
        // only, shape not guaranteed stable.
        .route(
            "/customer-apps/{org_slug}/{app_slug}/debug",
            get(custom_apps_debug::get_debug),
        )
        // The data plane's query routes, the metric tree's twins, the one-shot
        // ask, its run stream and the automation run are
        // `oxy-api-custom-apps-agent`'s since domain CA3 (2026-12-02), merged
        // beside this tree on the same public seam by `oxy-server`.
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
        // Bundle chat history for the SDK Ask dock (`/threads`) is
        // `oxy-api-custom-apps-agent`'s too.
        // Bundle-SDK custom event ingest — `useTrackEvent("name", {...})`. Shares
        // the data-plane gate chain with `/query`. See `custom_apps_activity::post_event`.
        .route(
            "/customer-apps/{project_id}/events",
            post(custom_apps_activity::post_event).get(app_events::api::handlers::list_chain),
        )
        // App events, the staff endpoints `oxyc events` calls
        // (`app_events::api`): who publishes what and each listener's health,
        // one event and its chain, an app's feed and dead letters, and the
        // tools that redeliver, replay, discard and purge, and switch an
        // environment's events. Inline authentication and oxy-authz roles,
        // like the slug reads above; Postgres plus, for one event's body and a
        // purge, the org's OLTP store: FleetOk. `GET …/{org}/events?root=`
        // shares the path above with the bundle SDK's ingest.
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
        .with_state(state)
}

/// The staff console's CI publish tokens (`/api/admin/app-publish-tokens`),
/// mounted under `/api/admin` through the admin seam. One section behind
/// `PlatformApps`, the capability `oxy-app`'s `admin::router` gave it before
/// the admin split (PR 2) moved `admin::app_publish_tokens` here. It declares
/// nothing: the console's `/{*rest}` FleetOk wildcard places it, as before.
pub fn admin_sections(state: CustomAppsState) -> Vec<oxy_surface_core::seams::AdminSection> {
    vec![oxy_surface_core::seams::AdminSection {
        capability: oxy_authz::Action::PlatformApps,
        reach: oxy_surface_core::seams::SectionReach::PerOrg,
        routes: admin_routes(state).with_state(()),
        decls: vec![],
    }]
}

/// Relative to `/admin`. Its own function so the route catalog can seed it.
/// `state` is applied inside (domain S1).
pub fn admin_routes(state: CustomAppsState) -> Router {
    Router::new()
        .merge(admin::app_publish_tokens::router())
        .with_state(state)
}

/// Every route [`public_routes`] mounts, and which pod may serve it. All FleetOk:
/// health reads the build store and Postgres, logs are ClickHouse reads plus
/// build-store maps, and the rest are Postgres and the secret store, which every
/// replica has — declared explicitly because the type gate
/// `RoleRouter::route_fleet` used to provide does not reach across the crate
/// line. Paths are absolute: the public seam merges this crate at the `/api` root.
pub fn public_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/customer-apps/{org_slug}/{app_slug}/health"),
        fleet("/customer-apps/health"),
        fleet("/customer-apps/{org_slug}/{app_slug}/logs"),
        fleet("/customer-apps/{org_slug}/{app_slug}/errors"),
        fleet("/customer-apps/{org_slug}/{app_slug}/invocations"),
        fleet("/custom-domains/authorize"),
        fleet("/custom-domains/session"),
        fleet("/custom-domains/tls-ask"),
        fleet("/customer-apps/publish/oidc-exchange"),
        fleet("/webhooks/apps/{org_slug}/{app_slug}/{function_name}"),
        fleet("/webhooks/apps-env/{environment}/{org_slug}/{app_slug}/{function_name}"),
        fleet("/apps/{org_slug}/{app_slug}/build-config"),
        fleet("/org-for-project/{project_id}"),
        fleet("/customer-apps/{org_slug}/{app_slug}/debug"),
        fleet("/projects/{project_id}/shell-context"),
        fleet("/projects/{project_id}/shell-context/mode"),
        fleet("/customer-apps/{project_id}/events"),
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

// Last in the file on purpose: `oxy-route-catalog`'s build script reads a file only up to
// its first `#[cfg(test)]`, and the route builders above must be in what it reads.
#[cfg(test)]
pub(crate) use oxy_surface_core::agent_fixture as custom_apps_agent_fixture;

/// The deployment's master key, which seals secrets at rest and from which
/// the provenance MACs' per-org keys derive (`oxy_custom_apps_data::events::
/// provenance`, `oltp_changes::provenance`): read here and handed to them, so
/// the domain names no platform crate (domain CA7).
pub(crate) fn master_key() -> [u8; 32] {
    oxy_platform::secrets::get_encryption_key()
}

/// The auth port every `oxy-authn` entry point in this crate is handed: this
/// process's platform database and master key (`oxy_platform::ProcessPlatformDb`).
pub(crate) fn auth_platform() -> oxy_authn::ports::AuthPlatform {
    oxy_authn::ports::AuthPlatform::new(oxy_platform::ProcessPlatformDb)
}

/// What the custom-app gate and resolver authenticate through (domain CA5):
/// the server's enforcer (`oxy_access::enforcer()`, the `ServerAuthz`
/// `AppState.authz` holds) and oxy-authn's authenticator over this process's
/// platform. Public so the server's tests run the gate as the routes do.
pub fn gate_auth() -> oxy_custom_apps::gate::GateAuth {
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
/// (`oxy_custom_apps::PlatformDatabase`): the gate's, the resolver's and the
/// app-admin check's (domain CA10).
pub(crate) fn platform_database() -> oxy_custom_apps::PlatformDatabase {
    std::sync::Arc::new(oxy_platform::ProcessPlatformDb)
}
