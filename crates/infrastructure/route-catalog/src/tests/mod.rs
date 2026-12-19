//! Completeness tests for the generated table — moved with it from
//! `oxy-app`'s `server::route_catalog`, whose types followed into this crate's
//! `route_catalog` module (decompose RC).

use std::collections::HashSet;

use super::{GENERATED_SCANNED_DIRS, GeneratedRoute, RouteDescription, catalog, searchable_fields};

mod admin_apps_alias_removed;
mod app_grant_scope;
mod custom_apps_source;
mod doc_dirs_watched;
mod factory_routes;
mod previews_read_only;
mod sandbox_agent_refusal;
mod sandbox_agent_stack;
mod sandbox_agent_staging_stack;
// `token_grant_scope`, the half of `factory_routes` that composes the served
// router's declarations, and `describe_reports_the_fleet_role` (it installs
// the real router's declarations) went up to `oxy-server`'s integration group
// (`route_catalog::`) in decompose RT: they need the real router.

fn routes() -> &'static [GeneratedRoute] {
    catalog().routes
}

fn surfaces() -> &'static [(&'static str, &'static str, &'static str)] {
    catalog().surfaces
}

fn search(needle: Option<&str>) -> Vec<&'static GeneratedRoute> {
    catalog().search(needle)
}

/// No route table is installed in this crate's tests, so the role is the
/// FleetOk label `classify` answered here before `describe` took the role from
/// its caller. What `describe` reports for a classified route is
/// `oxy-server`'s `route_catalog::describe` integration test.
fn describe(route: &'static GeneratedRoute) -> RouteDescription {
    catalog().describe(route, "fleet-ok")
}

/// Route groups that must survive any router refactor.
///
/// The bare count floor below cannot see a *shaped* loss: drop every route
/// under one nested builder and the total barely moves. This list is the
/// guard for that — one fragment per subtree the walker has to keep
/// reaching. It is deliberately about groups, not individual routes, so
/// adding or renaming an endpoint does not churn it.
///
/// A crate that mounts at **N** seams needs **N** entries, not one: a group
/// another builder already satisfies pins nothing. `oxy-api-tenancy`
/// fills two seams, and `/api/orgs` alone is satisfied by
/// `build_global_routes` — so without the org entry below, dropping its
/// org seed would lose eight endpoints with every guard still green.
///
/// (A full golden file would catch more, at the cost of a regenerate step
/// in every routing PR. If that trade ever looks right, this is the thing
/// to replace.)
const REQUIRED_GROUPS: &[&str] = &[
    // `oxy-server`'s two seams (`core_routes`): the probes on the public seam,
    // discovery on the catalog seam.
    "/api/health",
    "/api/_catalog",
    "/api/auth/",
    "/api/orgs",
    // The org seam of `oxy-api-tenancy`'s onboarding module; `/api/orgs` above does not
    // cover it (see the note on N seams).
    "/api/orgs/{org_id}/onboarding",
    // `oxy-api-documents`: one seam, two subtrees — the reads at the root
    // and the writes under the org, which `/api/orgs` above also cannot see.
    "/api/documents",
    "/api/orgs/{org_id}/documents",
    // `oxy-api-operating-graph`: one seam, two subtrees — work items at the
    // root, the registry under the org.
    "/api/work",
    "/api/orgs/{org_id}/locations",
    // Both seams of `oxy-api-frontline`: the org-admin routes, and the
    // PIN sign-in on the public seam.
    "/api/orgs/{org_id}/frontline",
    "/api/frontline/",
    // The four route seams of `oxy-api-identity`: the caller's tokens and an
    // org's API access on the api seam, the CLI's halves of `oxyc login` on the
    // public seam (`/api/auth/` above is its sign-in routes since 2026-11-15,
    // so the exchange pins the token half), and the staff sections on the
    // admin seam. Its workspace seam is `/api/{workspace_id}/api-tokens`
    // below — `/api-keys` was it until legacy API keys were removed.
    "/api/user/tokens",
    "/api/orgs/{org_id}/service-accounts",
    "/api/auth/cli/exchange",
    "/api/admin/standing-tokens",
    // `oxy-api-notifications`, on the api seam at the root.
    "/api/notifications",
    "/api/customer-apps",
    // `oxy-api-custom-apps`, on the public seam; `/api/customer-apps` above is
    // the admin console's mount and does not cover it.
    "/api/customer-apps/{org_slug}/{app_slug}/health",
    // `oxy-api-admin`'s assume-role, on the api seam at the root since the
    // admin split (2026-11-20); the walk of `build_global_routes` reached it
    // in-tree, now only its own seed does.
    "/api/assume",
    "/api/airhouse/",
    "/api/partners/",
    "/api/user/github/",
    // `oxy-api-github`'s webhook receiver, on the public seam since
    // 2026-11-15; `/api/user/github/` above is its api seam.
    "/api/webhooks/github",
    // `oxy-api-world-model`'s Toast order webhook, on the public seam since
    // 2026-11-15.
    "/api/webhooks/toast/orders",
    "/api/admin/compiles",
    "/api/admin/internal-jobs",
    "/api/admin/isolation-probe",
    "/api/admin/isolation-agent",
    "/api/admin/isolation",
    // `oxy-api-admin`'s feature-flag console, a section on the admin seam
    // since 2026-11-21 (the head of `admin::router`'s `staff_surface` chain
    // until then), and the org member's read beside it on the api seam.
    "/api/admin/feature-flags",
    "/api/orgs/{org_id}/feature-flags",
    // `oxy-api-admin`'s route-role table, a section on the admin seam since
    // 2026-11-21 (the last in-tree router of `admin::router` until then).
    "/api/admin/routing-manifest",
    // `oxy-api-workspace-health`, on the admin seam.
    "/api/admin/workspace-health",
    // The admin split (PR 1): three admin-seam groups that left `oxy-app`'s
    // `admin::router` — an org's subdomain (`oxy-api-tenancy`), Admin →
    // Metrics (`oxy-api-observability`) and the Explorer (`oxy-api-threads`).
    "/api/admin/orgs/{org_id}/subdomain",
    "/api/admin/metrics",
    "/api/admin/explorer",
    // `oxy-api-observability`'s own admin routes, on the same seed. Its seed
    // named a re-export, not a function, so they were missing from the catalog
    // until the admin split's first PR, with only a build warning to show it.
    "/api/admin/observability",
    // The admin split (PR 2): the partner registry (`oxy-api-tenancy`, its own
    // section) and the CI publish tokens (`oxy-api-custom-apps`).
    "/api/admin/partners",
    "/api/admin/app-publish-tokens",
    // The admin split (PR 4): the OLTP and Airhouse consoles' fleet lists
    // (`oxy-api-tenancy`, a section each; `oxy-api-data-plane`'s since
    // crate-depth B2). Their org- and workspace-keyed
    // routes sit under `/api/admin/orgs` and `/api/admin/workspaces`, already
    // required, so the catalog diff against main is what proves those.
    "/api/admin/oltp",
    "/api/admin/airhouse",
    // The admin split (PR 5): the user directory (`oxy-api-identity`).
    "/api/admin/users",
    // The admin split (2026-11-20): the platform audit log (`oxy-api-admin`,
    // a section on the admin seam). The walk of `admin::router` reached it
    // in-tree; now only its own seed does.
    "/api/admin/audit",
    // The admin split (PR 8b): the weekly usage report (`oxy-api-billing`,
    // two sections on the admin seam, a seed each). `/api/admin/usage-report`
    // alone would survive either seed's loss, so one path per seed.
    "/api/admin/usage-report/send-to-me",
    "/api/admin/usage-report/recipients",
    // The OAuth callbacks (`oxy-api-workspace-config`'s public seed since
    // 2026-11-21). The walk of `build_public_routes` reached them in-tree; its
    // workspace-seam half (the connects) is pinned by `/integrations` below.
    "/api/quickbooks/oauth/callback",
    // The admin split (2026-11-20): the grant table (`oxy-api-admin`, a
    // section on the admin seam). Reached by the walk of `admin::router`
    // in-tree, and required nowhere; now only its own seed reaches it.
    "/api/admin/app-admins",
    "/api/control/",
    "/api/fleet/",
    "/api/{workspace_id}/threads",
    "/api/{workspace_id}/agents",
    // `oxy-api-threads`' org chat, on the api seam since 2026-11-16.
    "/api/chat/channels",
    // Both seams of `oxy-api-workspaces` (2026-11-16): the org's workspace
    // list on the api seam, and a workspace's metadata, members and
    // Oxy-staff lockdown on the workspace seam.
    "/api/orgs/{org_id}/workspaces",
    "/api/{workspace_id}/meta",
    "/api/{workspace_id}/members",
    "/api/{workspace_id}/oxy-access",
    // Both seams of `oxy-api-semantic` (2026-11-16): the SQL execute, the
    // semantic explorer and the revision reads on the workspace seam, and the
    // SQL execute on the external one.
    "/api/{workspace_id}/sql/query",
    "/api/{workspace_id}/semantic",
    "/api/{workspace_id}/revision",
    "/external/api/{workspace_id}/sql/query",
    // The two below are `oxy-api-workspace-config`'s, on the workspace seam.
    "/api/{workspace_id}/databases",
    "/api/{workspace_id}/secrets",
    "/api/{workspace_id}/api-tokens",
    // The three below are `oxy-api-observability`'s, on the workspace seam.
    "/api/{workspace_id}/traces",
    "/api/{workspace_id}/metrics",
    "/api/{workspace_id}/execution-analytics",
    "/api/{workspace_id}/semantic",
    "/api/{workspace_id}/analytics",
    "/api/{workspace_id}/agentic-workflows",
    "/api/{workspace_id}/agentic-airway",
    // `oxy-api-automations`' two groups, on the workspace seam.
    "/api/{workspace_id}/agentic-schedules",
    "/api/{workspace_id}/automations",
    // `oxy-api-eval`'s eval runs (2026-11-21), on the workspace seam.
    "/api/{workspace_id}/evals/runs",
    "/api/{workspace_id}/world-model",
    "/api/{workspace_id}/sql/",
    // `oxy-api-previews`' workspace-seam share (2026-11-16); its previews
    // seam is pinned by the `previews_*` tests.
    "/api/{workspace_id}/compile/staging",
    "/api/{workspace_id}/integrations",
    "/api/{workspace_id}/onboarding",
    // `oxy-api-tenancy`'s own workspace-seam share (2026-11-16), which
    // `/onboarding` above does not cover.
    "/api/{workspace_id}/org-subdomain",
    // `oxy-api-airway`, on the workspace seam.
    "/api/{workspace_id}/source-uploads",
    "/api/{workspace_id}/cameras",
    // Both seams of `oxy-api-metric-monitoring`: the metric tree on the
    // workspace seam (`/api/{workspace_id}/semantic` above is the in-tree
    // semantic routes and does not cover it), and the anomaly inbox on the
    // external seam, which `/external/api/` below does not pin either.
    "/api/{workspace_id}/semantic/metric-tree",
    "/external/api/{workspace_id}/semantic/anomalies",
    "/external/api/",
];

/// Files that mount routes outside the trees the walker scans, each for a
/// reason. Kept explicit so a *new* one fails
/// [`every_route_tree_is_scanned`] instead of silently going unlisted —
/// which is how a whole sibling API crate would otherwise disappear.
const UNSCANNED_ROUTE_FILES: &[&str] = &[
    // The isolated agent's model proxy: `POST /v1/messages` on its own listener
    // (`OXY_ISOLATION_PROXY_PORT`), reached by an isolated environment with a
    // run token, never by the API's callers. Not an `/api` route, so not in
    // the catalog; its tests mount it the same way.
    "crates/server/src/isolation_agent/proxy.rs",
    "crates/server/src/isolation_agent/tests.rs",
    // The walker itself: `.route(` appears as a string literal.
    "crates/infrastructure/route-catalog/build_route_catalog.rs",
    // A test-only fixture router mirroring the `/customer-apps` serve mount,
    // `#[path]`-included by integration groups (it left `api-custom-apps`'
    // tests dir, which the walk skips, for the shared harness). Not a product mount.
    "crates/tooling/test-utils/harness/custom_apps/custom_app_functions_fixture.rs",
    // Mounts the SwaggerUI tree at the top level, outside `/api` —
    // deliberately out of scope (see module docs).
    "crates/server/src/commands/serve.rs",
    // The same `/customer-apps/{*path}` mount, built here (`outer`, which
    // `serve.rs` calls): outside `/api`, deliberately out of scope.
    "crates/server/src/custom_apps_seams.rs",
    // The `oxy worker --health-port` surface: /healthz, /readyz, /metrics.
    // `oxy-commands`' since domain G-root-a part 2 (audit B7; was
    // `crates/server/src/worker_health.rs`), with the `/metrics` route built
    // by `oxy-server`'s worker host (`WorkerComposition::metrics_router`).
    "crates/composition/commands/src/worker/health.rs",
    "crates/server/src/commands/worker.rs",
    // The `OXY_METRICS_PORT` surface on serve/ide: `/metrics`, on its own
    // listener rather than the product router. Not an API route and
    // deliberately not in the catalog — it is scraped in-cluster, carries
    // no `/api` prefix, and is not something an `oxyc` user calls.
    "crates/server/src/metrics_server.rs",
    // Test files, not route trees. They name `route_fleet` / `route_ide` in
    // assertions and fixtures, and the walker learned those markers when the
    // routers moved to `RoleRouter` — so they started looking like mounts.
    "crates/server/src/role_manifest_tests.rs",
    "crates/server/src/role_middleware_tests.rs",
    // Fixture routers for the sandbox-agent-token body assertions.
    "crates/infrastructure/app-core/src/agent_body_tests.rs",
    // Fixture router for the environment guard's held-workspace-action tests.
    "crates/infrastructure/host-dispatch/src/custom_app_env_request_workspace_actions_tests.rs",
    // Fixture routers for the subdomain rewrite's ordering tests (split out of
    // `custom_apps_host_dispatch.rs` with depth D5, where they sat under
    // `#[cfg(test)]` and the walk skipped them).
    "crates/infrastructure/host-dispatch/src/custom_apps_host_dispatch_tests.rs",
    // Unit-test router exercising the fail-closed guard against a platform
    // database whose every connect fails; not a served route.
    "crates/access/core/src/no_database_tests.rs",
    // Fixture routers for the staff gate's path-id fence and platform-wide
    // section tests (`AdminScope`, #5026); not a served route.
    "crates/access/core/src/staff/admin_scope_tests.rs",
    // Fixture routers for the custom-app seams' outer-mount tests (split out of
    // `custom_apps_seams.rs` to keep it under the file-size limit, where they
    // sat under `#[cfg(test)]` and the walk skipped them); not a served route.
    "crates/server/src/custom_apps_seams_tests.rs",
];

/// The floor exists so a router refactor the lexical walker can no longer
/// follow fails here instead of quietly emptying `oxyc routes`.
#[test]
fn catalog_covers_the_whole_surface() {
    assert!(
        routes().len() > 400,
        "route catalog collapsed to {} entries — build_route_catalog.rs can no longer \
         follow the router source. Check the SEEDS list and the .nest/.merge walk.",
        routes().len()
    );
}

/// Complements the count floor: a nested subtree can vanish whole without
/// moving the total much, but not without emptying one of these.
#[test]
fn every_route_group_survives() {
    for group in REQUIRED_GROUPS {
        assert!(
            routes().iter().any(|r| r.path.starts_with(group)),
            "no routes left under {group:?} — a builder the walk used to \
             reach is no longer being followed"
        );
    }
}

/// The catalog is only as complete as `SOURCE_DIRS`, and adding a tree to
/// that list is a step someone will forget — adding `oxy-api-partner-console`
/// took four separate list edits. This walks the workspace and fails on any
/// file that mounts routes from outside the scanned trees and is not a
/// known, reasoned exception.
///
/// Reads the checkout, so it no-ops where the sources are not present.
#[test]
fn every_route_tree_is_scanned() {
    let root = repo_root();
    let crates = root.join("crates");
    if !crates.is_dir() {
        return;
    }

    let mut unscanned = Vec::new();
    collect_route_files(&crates, &root, &mut unscanned);
    unscanned.retain(|rel| {
        !GENERATED_SCANNED_DIRS
            .iter()
            .any(|(dir, _)| rel.starts_with(&format!("{dir}/")))
            && !UNSCANNED_ROUTE_FILES.contains(&rel.as_str())
    });
    unscanned.sort();

    assert!(
        unscanned.is_empty(),
        "these files mount routes but sit outside every scanned tree, so \
         `oxyc routes` will not list them: {unscanned:#?}\n\
         Add the tree to SOURCE_DIRS in crates/infrastructure/route-catalog/build_route_catalog.rs, \
         or add the file to UNSCANNED_ROUTE_FILES with the reason."
    );

    for known in UNSCANNED_ROUTE_FILES {
        assert!(
            root.join(known).exists(),
            "UNSCANNED_ROUTE_FILES lists {known:?}, which no longer exists — \
             remove the stale entry."
        );
    }
}

/// Every scanned tree has to actually produce routes.
///
/// `every_route_tree_is_scanned` closes one half — a tree that declares
/// routes and is not listed. This closes the other: a tree that *is*
/// listed but is never walked, because whoever added it to `SOURCE_DIRS`
/// forgot the matching `SEEDS` entry. That combination is otherwise
/// completely silent — the crate gets indexed, no seed warning fires
/// (those only report a seed that is listed and no longer resolves), and
/// no count moves.
///
/// Granularity is the *tree*, which is the unit a new sibling crate
/// arrives as. A single builder going unreached inside a tree that still
/// contributes elsewhere is not caught here — `every_route_group_survives`
/// is the guard for that shape.
#[test]
fn every_scanned_tree_contributes_routes() {
    // Trees that only compose: every route they reach is mounted by another
    // tree's builder, so the count attributes none to them. They stay in
    // `SOURCE_DIRS` because the seeds name their builders
    // (`build_global_routes`, `build_workspace_routes`). `oxy-server`'s router
    // joined this list when the `--local` `/setup/*` pair, the last routes it
    // mounted itself, left.
    const COMPOSITION_ONLY: &[&str] = &["crates/server/src/router"];
    for known in COMPOSITION_ONLY {
        assert!(
            GENERATED_SCANNED_DIRS.iter().any(|(dir, _)| dir == known),
            "COMPOSITION_ONLY lists {known:?}, which is no longer scanned — remove the entry."
        );
    }
    for (dir, contributed) in GENERATED_SCANNED_DIRS {
        if COMPOSITION_ONLY.contains(dir) {
            continue;
        }
        assert!(
            *contributed > 0,
            "{dir:?} is in SOURCE_DIRS but produced no routes. Most likely its \
             builder has no entry in SEEDS (crates/infrastructure/route-catalog/build_route_catalog.rs), so \
             the tree is indexed and never walked — remove the tree or wire up the \
             seed. Also possible, if rarer: every route it mounts duplicates \
             another tree's, since the count is taken after `collect`'s dedup."
        );
    }
}

/// Repo-relative paths of every non-test source file containing a
/// `.route(` mount.
///
/// Mirrors two of the walker's skip rules by hand — `tests` directories
/// and the `#[cfg(test)]` truncation. Kept in step with `collect_dir` and
/// `truncate_at_test_module` in `crates/infrastructure/route-catalog/build_route_catalog.rs`: if
/// either changes, change this too, or the test starts reporting files the
/// walker would never have looked at.
fn collect_route_files(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "tests" && name != "target" && name != "node_modules" {
                collect_route_files(&path, root, out);
            }
            continue;
        }
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        // `#[cfg(test)]` modules build probe routers that never ship.
        let src = text.split("\n#[cfg(test)]").next().unwrap_or_default();
        if src.contains(".route(")
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

#[test]
fn every_surface_is_reachable() {
    let found: HashSet<&str> = routes().iter().map(|r| r.surface).collect();
    for (surface, _, _) in surfaces() {
        assert!(
            found.contains(surface),
            "no routes found for the {surface:?} surface — its seed in \
             build_route_catalog.rs no longer resolves"
        );
    }
}

/// One landmark per surface. These are load-bearing endpoints; if the walk
/// stops reaching one, the help is lying to whoever reads it.
#[test]
fn landmark_routes_are_present() {
    for (method, path) in [
        ("GET", "/api/health"),
        ("GET", "/api/user"),
        ("GET", "/api/orgs"),
        ("GET", "/api/orgs/{org_id}/workspaces"),
        ("GET", "/api/customer-apps"),
        ("GET", "/api/{workspace_id}/threads"),
        ("GET", "/api/{workspace_id}/agents"),
        ("POST", "/api/{workspace_id}/sql/query"),
        ("POST", "/api/{workspace_id}/semantic"),
        ("POST", "/external/api/{workspace_id}/sql/query"),
    ] {
        assert!(
            routes()
                .iter()
                .any(|r| r.method == method && r.path == path),
            "landmark route {method} {path} missing from the catalog"
        );
    }
}

/// `oxy-api-custom-apps` mounts on three seams (api, workspace, public) and the
/// catalog reaches each through its own seed. One route per seam and per tree, so a
/// seed that stops resolving (or a source file the walk truncates early) fails here
/// instead of dropping the console from `oxyc routes`.
#[test]
fn the_custom_app_routes_are_catalogued_on_every_seam() {
    for (method, path) in [
        ("GET", "/api/apps/mine"),
        ("GET", "/api/me/apps"),
        ("GET", "/api/me/appearance"),
        ("PUT", "/api/me/appearance"),
        ("GET", "/api/home/widgets"),
        ("GET", "/api/home/preferences"),
        ("PUT", "/api/home/preferences"),
        (
            "POST",
            "/api/home/widgets/{app_id}/{widget}/actions/{action}",
        ),
        ("GET", "/api/orgs/{org_id}/home"),
        ("PUT", "/api/orgs/{org_id}/home/layout"),
        ("DELETE", "/api/orgs/{org_id}/home/layout"),
        ("POST", "/api/customer-apps"),
        ("GET", "/api/customer-apps/{id}/secrets"),
        (
            "POST",
            "/api/customer-apps/{id}/environments/{name}/promote",
        ),
        // Promote checks (`custom_apps_build_checks`), on the console tree.
        ("GET", "/api/customer-apps/{id}/builds/{build}/checks"),
        (
            "POST",
            "/api/customer-apps/{id}/builds/{build}/checks/rerun",
        ),
        (
            "GET",
            "/api/customer-apps/{id}/builds/{build}/checks/files/{name}",
        ),
        (
            "POST",
            "/api/customer-apps/{id}/builds/{build}/checks/changes/seen",
        ),
        // Their five runner routes, merged into the nest outside its layers.
        (
            "POST",
            "/api/customer-apps/{id}/builds/{build}/checks/claim",
        ),
        (
            "POST",
            "/api/customer-apps/{id}/builds/{build}/checks/functions/settle",
        ),
        (
            "GET",
            "/api/customer-apps/{id}/builds/{build}/checks/stylesheets",
        ),
        (
            "POST",
            "/api/customer-apps/{id}/builds/{build}/checks/report",
        ),
        (
            "PUT",
            "/api/customer-apps/{id}/builds/{build}/checks/files/{name}",
        ),
        ("GET", "/api/customer-apps/oxy-access"),
        ("POST", "/api/customer-apps/publish"),
        ("GET", "/api/{workspace_id}/custom-apps"),
        ("POST", "/api/{workspace_id}/custom-apps/{app_id}/secrets"),
        ("GET", "/api/{workspace_id}/shared-secrets"),
        ("PUT", "/api/{workspace_id}/shared-secrets/{secret_id}"),
        ("POST", "/api/customer-apps/publish/oidc-exchange"),
        (
            "POST",
            "/api/webhooks/apps/{org_slug}/{app_slug}/{function_name}",
        ),
        ("GET", "/api/apps/{org_slug}/{app_slug}/build-config"),
        ("GET", "/api/projects/{project_id}/shell-context"),
        ("GET", "/api/projects/{project_id}/shell-context/mode"),
        ("PUT", "/api/projects/{project_id}/shell-context/mode"),
        ("POST", "/api/customer-apps/{project_id}/events"),
    ] {
        assert!(
            routes()
                .iter()
                .any(|r| r.method == method && r.path == path),
            "custom-app route {method} {path} missing from the catalog"
        );
    }
}

/// The previews tree is mounted beside the workspace tree, reached by its
/// own seed in `build_route_catalog.rs`; its fleet routes must be listed
/// too, or `oxyc routes previews` hides the checks endpoint.
#[test]
fn the_previews_checks_route_is_catalogued() {
    assert!(
        routes()
            .iter()
            .any(|r| r.method == "GET" && r.path == "/api/{workspace_id}/previews/checks"),
        "GET /api/{{workspace_id}}/previews/checks missing from the catalog"
    );
}

/// The held procedure runs routes, from the same seed.
#[test]
fn the_previews_runs_routes_are_catalogued() {
    for (method, path) in [
        ("POST", "/api/{workspace_id}/previews/runs"),
        ("GET", "/api/{workspace_id}/previews/runs"),
        ("GET", "/api/{workspace_id}/previews/runs/{run_id}"),
    ] {
        assert!(
            routes()
                .iter()
                .any(|r| r.method == method && r.path == path),
            "{method} {path} missing from the catalog"
        );
    }
}

/// Airway samples' sandbox sources, from the same seed.
#[test]
fn the_previews_sources_routes_are_catalogued() {
    for method in ["GET", "PUT"] {
        assert!(
            routes()
                .iter()
                .any(|r| r.method == method && r.path == "/api/{workspace_id}/previews/sources"),
            "{method} /api/{{workspace_id}}/previews/sources missing from the catalog"
        );
    }
}

#[test]
fn paths_are_well_formed() {
    for r in routes() {
        assert!(
            r.path.starts_with("/api/") || r.path.starts_with("/external/api/"),
            "route {} {} is mounted outside the API surface",
            r.method,
            r.path
        );
        assert!(
            !r.path.contains("//"),
            "route {} has an empty path segment",
            r.path
        );
        assert!(
            r.method.chars().all(|c| c.is_ascii_uppercase()),
            "method {:?} should be uppercase",
            r.method
        );
    }
}

#[test]
fn entries_are_unique() {
    let mut seen = HashSet::new();
    for r in routes() {
        assert!(
            seen.insert((r.method, r.path, r.surface)),
            "duplicate catalog entry {} {} ({})",
            r.method,
            r.path,
            r.surface
        );
    }
}

/// The point of harvesting prose is that a caller learns what a route does
/// without the source. If the harvest breaks, the routes are still listed
/// and nothing else fails — so assert on it explicitly.
#[test]
fn a_good_share_of_routes_carry_prose() {
    let documented = routes()
        .iter()
        .filter(|r| !r.description.is_empty() || !r.note.is_empty())
        .count();
    assert!(
        documented * 3 > routes().len(),
        "only {documented} of {} routes carry a description or a note — the doc \
         harvest in build_route_catalog.rs stopped resolving handlers",
        routes().len()
    );
}

#[test]
fn describe_reports_the_surface_credential() {
    let health = routes()
        .iter()
        .find(|r| r.path == "/api/health")
        .expect("health route");
    let described = describe(health);
    assert_eq!(described.surface, "public");
    assert!(described.credential.contains("no credential"));
}

#[test]
fn search_filters_by_any_searchable_field() {
    let hits = search(Some("threads"));
    assert!(!hits.is_empty());
    // ASSERTED THROUGH `searchable_fields`, not against `path`. This test
    // used to require every hit's PATH to contain the needle, which was
    // true only while the filter read three fields. Now that it reads
    // `description` too, a hit whose doc comment says "threads" is correct
    // behaviour — and the old assertion would have called it a defect the
    // first time a handler doc moved.
    for hit in &hits {
        assert!(
            searchable_fields(hit)
                .iter()
                .any(|f| f.to_lowercase().contains("threads")),
            "{} {} was returned but contains the needle in no searchable field",
            hit.method,
            hit.path
        );
    }
    assert_eq!(search(None).len(), routes().len());
}

/// Every surface the catalog advertises has at least one route on it.
///
/// A surface with no routes is worse than a missing one: `oxyc routes`
/// renders its heading and credential line, so the reader is told the
/// surface exists and shown nothing under it.
#[test]
fn every_advertised_surface_has_routes() {
    for (surface, label, _) in surfaces() {
        assert!(
            routes().iter().any(|r| r.surface == *surface),
            "the {label:?} surface is advertised but has no routes"
        );
    }
    assert!(routes().iter().any(|r| r.path == "/api/health"));
    assert!(
        routes()
            .iter()
            .any(|r| r.path.starts_with("/external/api/"))
    );
}

/// The workspace root: the nearest ancestor of this crate that holds
/// `Cargo.lock`. Walked rather than counted in `..` hops, so moving the crate
/// cannot point the source walks at the wrong tree. Outside a checkout it is
/// the crate itself, where the walks find no sources and no-op as before.
pub(crate) fn repo_root() -> std::path::PathBuf {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .ancestors()
        .find(|p| p.join("Cargo.lock").is_file())
        .unwrap_or(manifest)
        .to_path_buf()
}
