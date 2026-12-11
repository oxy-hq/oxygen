//! Custom Apps HTTP surface: the staff console and logs
//! — what is left of the custom-app vertical's one surface crate
//! after its pieces were cut out as siblings `oxy-server` mounts. `sourcemap`
//! links into this crate and the one binary that composes it, not into
//! `oxy-app` and every one of its test binaries; V8 went with the functions
//! surface (custom-apps split C8).
//!
//! - The `/customer-apps/{*path}` route that serves a published bundle, the
//!   client it injects, its beacon, health, the custom-domain handoff and the
//!   live tail are `oxy-api-custom-apps-serve`'s since custom-apps split C7, a
//!   sibling `oxy-server` mounts; the tail's console routes arrive in
//!   [`routes`] as `console`, beside the notifications surface's "Test
//!   notifications" (`oxy_api_notifications::console_test`).
//! - [`logs`]: `/customer-apps/{org}/{app}/logs`, `/errors`
//!   ([`sourcemap`] resolves an error's stack for `/errors`).
//! - The Oxy Functions host, its V8 runtime, the queued function job and the
//!   provider webhooks are `oxy-api-custom-apps-functions`' since custom-apps
//!   split C8, a sibling `oxy-server` mounts; the console reaches the host
//!   through the ports it owns (`admin::apps::data::AppDataStores` and the
//!   state's `InboxWriter`).
//! - Publish, promote and rollback are `oxy-api-custom-apps-publish`'s
//!   (custom-apps split C10b), a sibling this crate does not name: its routes
//!   arrive in [`routes`] as [`PublishRoutes`]. The environments (sandboxes,
//!   secrets, migrations, non-production, schedules, the staging held list) are
//!   `oxy-api-custom-apps-environments`' since custom-apps split C6, another
//!   sibling `oxy-server` mounts: their console routes arrive in [`routes`] as
//!   [`EnvironmentRoutes`].
//! - [`admin`]: the staff console, `/api/customer-apps`, behind
//!   [`admin::apps::guarded`], and the CI publish tokens,
//!   `/api/admin/app-publish-tokens`, on the admin seam ([`admin_sections`]).
//! - [`availability`]: the reading the list rows carry. The Activity tab's
//!   reads are `admin::apps::activity`.
//! - The launcher's reads (the person's apps and appearance, the home widgets,
//!   the workspace app list, the shell context, the debug snapshot, the
//!   bundle SDK's event ingest and the data-plane gates they share) are
//!   `oxy-api-custom-apps-launcher`'s since custom-apps split C11a, a sibling
//!   `oxy-server` mounts beside this crate's trees. It reads the console's app
//!   verdicts through `oxy_custom_apps::verdicts::AppVerdicts`, whose adapter
//!   `oxy-server` builds over [`admin::apps::verdict::verdicts_for`].
//!
//! What this crate takes from lower crates is in `oxy-custom-apps` (the serve
//! resolver, the gate, the build store and its byte cache, the manifest, storage,
//! the usage queue) and `oxy-surface-core` (the agent-token body, the function seam
//! traits, the admin and seam types), `oxy-workspace-runtime`, `oxy-compile-runtime`
//! and `oxy-previews` (the semantic boundary, the metric-tree executor, the
//! queued-run machinery, the preview queue). It takes nothing from `oxy-app`
//! (decompose SD, 2026-11-24). The demo seed is `oxy-custom-apps-seed`'s since
//! custom-apps split C11c (its `example_apps` seam, handed `DemoSeedFacts`, is
//! wired by `oxy-server`), and the test router helpers are `oxy-server`'s, a
//! dev-dependency. The sandbox serve-tree fence (`serve_tree_refuses`) is
//! `oxy_custom_apps::sandbox_reach`.
//!
//! Mounted by the `oxy-server` composition root through these seams. The three
//! trees ([`routes`], [`public_routes`] and [`admin_sections`]) are concrete
//! over [`CustomAppsState`] (domain S1), which `oxy-server`'s state seams build
//! from `AppState` and apply here:
//!
//! - [`routes`] on `SurfaceSeams::api` (authenticated, cloud only), with
//!   [`route_roles`];
//! - [`public_routes`] on `SurfaceSeams::public`, merged beside oxy-app's
//!   `build_public_routes` with **no** auth layer. Each handler authenticates
//!   inline (a session cookie, a bearer token, or an HMAC), and does so before it
//!   looks the app up, so an anonymous caller cannot tell whether an app exists;
//! - [`admin_sections`] on `SurfaceSeams::admin`, inside `/api/admin`;
//! - the task executors and background jobs, which
//!   `oxy-server`'s `custom_apps_seams` builds from the items below (the
//!   function runtime and the `oxy migrate` report are
//!   `oxy-api-custom-apps-functions`', custom-apps split C8).

// The serve route's chained cache, store and function futures exceed the default
// type-layout query depth of 128, as the same code did in `oxy-app`.
#![recursion_limit = "256"]

pub mod admin;
mod state;
pub mod task_queue;
pub mod usage;

pub use state::CustomAppsState;
pub use usage::{availability, open_builds};

// Every grouped module at the root, where its paths have always been.
pub use admin::{
    catalog_installs, custom_app_template, custom_apps_scaffold, custom_apps_usage_backfill,
    custom_apps_usage_purge, custom_domains_admin, logs, sourcemap,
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
/// (`oxy_custom_apps::agent`) and the token the resolver notes for the usage
/// count that wraps `/fn` and `/logs` (`oxy_custom_apps::usage_probe`).
pub mod custom_apps_agent {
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

/// A staging build's semantic pin and the request that names one. A
/// revision's pinnability, over the compile crate's pin rule, is this
/// surface's since domain CA4: it reads `oxy-compile`'s validity cache, which
/// the domain does not depend on. A publish's requested pin is the publish's
/// own check (`oxy_api_custom_apps_publish::custom_apps_publish::validate_pin_for_publish`, custom-apps
/// split C10b-prep).
pub mod custom_apps_staging_pin {
    pub use oxy_compile::servability::PinRefusal;
    pub use oxy_custom_apps::staging_pin::request;
    pub use oxy_custom_apps::staging_pin::request::{APP_HEADER, staging_pin_for_data_request};
    pub use oxy_custom_apps::staging_pin::{
        EnvironmentPin, PinNotReady, SemanticPinNotice, effective_pin, environment_pin, pin_drift,
        pinned_revision_for,
    };
    pub use oxy_shared::pin_scope::{cache_partition, current_staging_pin, with_staging_pin};
    use sea_orm::DatabaseConnection;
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
}

use axum::Router;
use axum::routing::get;
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};

const FLEET: RouteRole = RouteRole::FleetOk;

const fn fleet(path: &'static str) -> RouteRoleDecl {
    RouteRoleDecl {
        method: "*",
        path,
        role: FLEET,
    }
}

/// The authenticated routes: the staff console at `/customer-apps` and the
/// caller's own app list. The launcher's (`/me/*`, `/home/*`, the org home) are
/// `oxy-api-custom-apps-launcher`'s since custom-apps split C11a, merged beside
/// this tree by `oxy-server` (`custom_apps_api_routes`).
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
/// [`BuildCheckRoutes`]. `environments` are the environments' console routes
/// (custom-apps split C6, see [`EnvironmentRoutes`]); `publish` are the publish
/// saga's (custom-apps split C10b), mounted the same way: see [`PublishRoutes`].
/// `console` are the console routes sibling surfaces hand in, built by
/// `oxy-server` (`custom_apps_console_routes`) and merged under the same guard
/// stack, in the same place: the live tail and the outbox
/// (`oxy_api_custom_apps_serve::console_routes`, custom-apps split C7) and
/// "Test notifications" (`oxy_api_notifications::console_test`, notifications
/// contracts PR4).
pub fn routes(
    state: CustomAppsState,
    checks: BuildCheckRoutes,
    environments: EnvironmentRoutes,
    publish: PublishRoutes,
    console: Router<CustomAppsState>,
) -> Router {
    let platform = &state.platform.clone();
    Router::new()
        .route("/apps/mine", get(admin::apps::handlers::list_my_apps))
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
                    // The environments' console routes: the caller's staging
                    // holds, an app's secrets, its sandboxes (create, list,
                    // show, delete, diff, planes, reset) and an environment's
                    // schedules (`oxy_api_custom_apps_environments::console_routes`,
                    // custom-apps split C6), under this stack like the rest of
                    // the console, which still covers every one of them.
                    .merge(environments.console)
                    // Org / project browser: every workspace that granted Oxy
                    // access, flattened with its org + grant metadata. See
                    // `admin::oxy_access`.
                    .route("/oxy-access", get(admin::oxy_access::list_grants))
                    // The live tail and the outbox of one environment
                    // (`oxy-api-custom-apps-serve`'s, custom-apps split C7)
                    // and "Test notifications" (`oxy-api-notifications`'),
                    // handed in by `oxy-server` and kept under the four layers
                    // where they always were.
                    .merge(console)
                    // The publish saga's console routes, promote and rollback
                    // (environments design §5.5a) and the trusted-publishing
                    // config (`oxy_api_custom_apps_publish::console_routes`),
                    // under this stack like the rest of the console. Each
                    // handler also refuses a sandbox agent token and a publish
                    // token.
                    .merge(publish.console),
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
            // (`oxy_api_custom_apps_publish::after_guard_routes`, with its
            // raised body limit.)
            .merge(publish.after_guard)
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

/// The environments' console routes (`oxy-api-custom-apps-environments`, a
/// sibling this crate does not name, custom-apps split C6), built by
/// `oxy-server` and handed to [`routes`], which merges them inside the
/// `/customer-apps` nest's guard stack ([`admin::apps::guarded`]), where they
/// have always been: all four layers cover them. Required: a tree without them
/// has no sandboxes, secrets console or schedules. Its state is applied
/// inside the piece (domain S1) and lifted into [`CustomAppsState`] by
/// `oxy-server`.
pub struct EnvironmentRoutes {
    pub console: Router<CustomAppsState>,
}

/// The publish saga's routes (`oxy-api-custom-apps-publish`, a sibling this
/// crate does not name, custom-apps split C10b), built by `oxy-server` and
/// handed to [`routes`], which mounts them in the `/customer-apps` nest where
/// they have always been. Both are required. Each has its state (the
/// `Publisher` of the [`CustomAppsState`] it is mounted beside) applied inside
/// the piece and is lifted into this tree's state by `oxy-server`. The OIDC
/// exchange, the piece's public route, rides the public seam beside
/// [`public_routes`], merged by `oxy-server`.
pub struct PublishRoutes {
    /// Promote, rollback and the trusted-publisher config, merged before the
    /// nest's guard stack ([`admin::apps::guarded`]), so all its layers cover
    /// them.
    pub console: Router<CustomAppsState>,
    /// `POST /publish` with its 64 MB body limit, merged after it: neither
    /// app-admin-gated nor blocked-while-acting; `publish()` decides.
    pub after_guard: Router<CustomAppsState>,
}

/// The AppDetail "Activity" tab's reads, under [`routes`]' guard stack.
fn activity_routes() -> Router<CustomAppsState> {
    Router::new()
        // Activity (usage tracking) — see `admin::apps::activity`.
        // Reads usage through `oxy_custom_apps::usage_reads` to
        // power the AppDetail "Activity" tab.
        .route(
            "/{id}/activity/summary",
            get(admin::apps::activity::get_summary),
        )
        .route(
            "/{id}/activity/visitors",
            get(admin::apps::activity::get_visitors),
        )
        .route(
            "/{id}/activity/events",
            get(admin::apps::activity::get_events),
        )
}

/// What [`routes`] declares about pod placement: all FleetOk (registry rows plus
/// S3 bundles, a queued teardown, Postgres reads — no working copy). Relative to
/// the tree the seam merges into; the router adds the `/api` prefix.
pub fn route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/apps/mine"),
        fleet("/customer-apps/{*rest}"),
        fleet("/customer-apps"),
    ];
    ROLES
}

/// The routes that authenticate inline (or by an HMAC) and so sit outside the
/// auth stack.
///
/// External liveness for one published app (`/health`) and the custom-domain
/// handoff sit beside this tree on the same public seam since custom-apps
/// split C7: they are `oxy-api-custom-apps-serve`'s `public_routes`.
///
/// Per-app debuggability — persisted Oxy Function output, and browser errors
/// with source maps applied server-side — has the same inline AUTHENTICATION as
/// its neighbours, but a narrower AUTHORIZATION: both call `require_app_admin`,
/// because function log output is what the author printed while debugging, not
/// the app's own data that every org member may already see.
///
/// The provider webhooks that queue a function run are
/// `oxy-api-custom-apps-functions`' since custom-apps split C8 (`public_routes`
/// there), merged beside this tree on the same public seam by `oxy-server`.
///
/// The one-shot ask, which needs the driver ports, left with the rest of the
/// data plane for `oxy-api-custom-apps-agent` (domain CA3, 2026-12-02), so this
/// tree takes none: `oxy-server` merges it on the public seam directly again.
/// `state` is applied inside (domain S1).
pub fn public_routes(state: CustomAppsState) -> Router {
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
        // The trusted-publishing OIDC exchange is `oxy-api-custom-apps-publish`'s
        // since custom-apps split C10b, merged beside this tree on the same
        // public seam by `oxy-server`.
        // The provider webhooks are `oxy-api-custom-apps-functions`' since
        // custom-apps split C8, merged beside this tree by `oxy-server`.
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
        // The admins' diagnostic snapshot (`/customer-apps/{org}/{app}/debug`)
        // is `oxy-api-custom-apps-launcher`'s since custom-apps split C11a,
        // merged beside this tree on the same public seam by `oxy-server`.
        // The data plane's query routes, the metric tree's twins, the one-shot
        // ask, its run stream and the automation run are
        // `oxy-api-custom-apps-agent`'s since domain CA3 (2026-12-02), merged
        // beside this tree on the same public seam by `oxy-server`.
        // The shell bootstrap, its light/dark mode and the bundle SDK's event
        // ingest (`/projects/{project_id}/shell-context{,/mode}`,
        // `POST /customer-apps/{project_id}/events`) are
        // `oxy-api-custom-apps-launcher`'s since custom-apps split C11a, and
        // bundle chat history (`/threads`) is `oxy-api-custom-apps-agent`'s;
        // both merged beside this tree on the public seam by `oxy-server`.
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
/// logs are ClickHouse reads plus
/// build-store maps, and the rest are Postgres and the secret store, which every
/// replica has — declared explicitly because the type gate
/// `RoleRouter::route_fleet` used to provide does not reach across the crate
/// line. Paths are absolute: the public seam merges this crate at the `/api` root.
pub fn public_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/customer-apps/{org_slug}/{app_slug}/logs"),
        fleet("/customer-apps/{org_slug}/{app_slug}/errors"),
        fleet("/customer-apps/{org_slug}/{app_slug}/invocations"),
        fleet("/apps/{org_slug}/{app_slug}/build-config"),
        fleet("/org-for-project/{project_id}"),
    ];
    ROLES
}

// Last in the file on purpose: `oxy-route-catalog`'s build script reads a file only up to
// its first `#[cfg(test)]`, and the route builders above must be in what it reads.
#[cfg(test)]
pub(crate) use oxy_surface_core::agent_fixture as custom_apps_agent_fixture;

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
