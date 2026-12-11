//! The custom-app pieces' route-catalog seeds: the console (`oxy-api-custom-apps`),
//! the launcher and operate cut out of it (custom-apps split C11), and the
//! siblings `oxy-server` hands into its trees. Their own list since custom-apps
//! split C11b, out of `build_route_catalog.rs`'s `SEEDS`, which walks it after
//! its own; the entries and their notes are as they were there.

use super::{Seed, seed};

pub(super) const SEEDS: &[Seed] = &[
    // `oxy-api-custom-apps` fills two seams here. `SurfaceSeams::public`: the health,
    // logs and client-error reads, the OIDC exchange, the app webhooks and the
    // bundle SDK's reads authenticate inline (or by an HMAC), so they sit beside
    // the public tree. `SurfaceSeams::api`: the staff console at `/customer-apps`
    // and `/apps/mine`. (Its `/customer-apps/{*path}` route rides
    // the outer mount `serve` builds, beside `/api`, and is not a catalog route.)
    seed("public", "/api", "oxy_api_custom_apps", "public_routes"),
    // The launcher (custom-apps split C11a): its shell context, mode, debug
    // snapshot and event ingest merged on the same public seam, its `/me/*`,
    // `/home/*` and org home beside the console on the api seam, and the
    // workspace's own `/custom-apps` on the workspace seam.
    seed(
        "public",
        "/api",
        "oxy_api_custom_apps_launcher",
        "public_routes",
    ),
    seed("org", "/api", "oxy_api_custom_apps_launcher", "routes"),
    // The operator log reads: the operate piece, out of `public_routes` above in
    // custom-apps split C11b, merged on the same public seam by `oxy-server`.
    seed(
        "public",
        "/api",
        "oxy_api_custom_apps_operate",
        "public_routes",
    ),
    // The data plane, the metric tree's twins, the one-shot ask, its run
    // stream, the automation run and the bundle's thread history: the agent
    // piece, out of `oxy_api_custom_apps::public_routes` in domain CA3
    // (2026-12-02), merged on the same public seam by `oxy-server`.
    seed("public", "/api", "oxy_api_custom_apps_agent", "routes"),
    // App events' staff routes and an event's chain: the data piece, out of
    // `oxy_api_custom_apps::public_routes` in custom-apps split C5, merged
    // into that tree by `oxy-server` (`custom_apps_public_routes`).
    seed(
        "public",
        "/api",
        "oxy_api_custom_apps_data",
        "public_routes",
    ),
    // The provider webhooks that queue a function run: the functions piece,
    // out of `oxy_api_custom_apps::public_routes` in custom-apps split C8,
    // merged on the same public seam by `oxy-server`.
    seed(
        "public",
        "/api",
        "oxy_api_custom_apps_functions",
        "public_routes",
    ),
    // The publish saga's OIDC exchange, out of `oxy_api_custom_apps::public_routes`
    // in custom-apps split C10b, merged on the same public seam by `oxy-server`.
    seed(
        "public",
        "/api",
        "oxy_api_custom_apps_publish",
        "public_routes",
    ),
    // The serve surface's health and custom-domain handoff, out of
    // `oxy_api_custom_apps::public_routes` in custom-apps split C7, merged on
    // the same public seam by `oxy-server`; and its live tail and outbox,
    // handed into the `/customer-apps` nest below.
    seed(
        "public",
        "/api",
        "oxy_api_custom_apps_serve::routes",
        "public_routes",
    ),
    seed(
        "org",
        "/api/customer-apps",
        "oxy_api_custom_apps_serve::routes",
        "console_routes",
    ),
    // The staff console's "Test notifications", `oxy_api_custom_apps`' until
    // notifications contracts PR4: handed into the same `/customer-apps` nest.
    seed(
        "org",
        "/api/customer-apps",
        "oxy_api_notifications::console_test",
        "console_routes",
    ),
    seed("org", "/api", "oxy_api_custom_apps", "routes"),
    // The operate piece (custom-apps split C11b): its read-backs, Run now and the
    // rest, handed into that `/customer-apps` nest inside its guard stack.
    seed(
        "org",
        "/api/customer-apps",
        "oxy_api_custom_apps_operate",
        "console_routes",
    ),
    // The publish saga (custom-apps split C10b): handed into that
    // `/customer-apps` nest, its console routes inside the guard stack and the
    // CI publish after it.
    seed(
        "org",
        "/api/customer-apps",
        "oxy_api_custom_apps_publish",
        "console_routes",
    ),
    seed(
        "org",
        "/api/customer-apps",
        "oxy_api_custom_apps_publish",
        "after_guard_routes",
    ),
    // The promote checks (domain CA3): handed into that `/customer-apps` nest.
    seed(
        "org",
        "/api/customer-apps",
        "oxy_api_custom_apps_build_checks",
        "console_routes",
    ),
    seed(
        "org",
        "/api/customer-apps",
        "oxy_api_custom_apps_build_checks",
        "runner_routes",
    ),
    // The environments (custom-apps split C6): their console routes handed
    // into the same `/customer-apps` nest, their app and shared secrets on the
    // workspace seam beside `oxy_api_custom_apps_launcher::workspace_routes`.
    seed(
        "org",
        "/api/customer-apps",
        "oxy_api_custom_apps_environments",
        "console_routes",
    ),
    seed(
        "workspace",
        "/api/{workspace_id}",
        "oxy_api_custom_apps_launcher",
        "workspace_routes",
    ),
    seed(
        "workspace",
        "/api/{workspace_id}",
        "oxy_api_custom_apps_environments",
        "workspace_routes",
    ),
    // And a fourth: the staff console's CI publish tokens
    // (`/app-publish-tokens*`), out of `oxy-app`'s `admin::app_publish_tokens`
    // in the admin split (PR 2), ride `SurfaceSeams::admin`, inside `/api/admin`.
    seed("org", "/api/admin", "oxy_api_custom_apps", "admin_routes"),
];
