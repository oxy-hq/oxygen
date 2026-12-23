//! `scripts/fleet-routes.tsv` against the roles the code declares.
//!
//! `scripts/fleet-assert.sh` reads that table to know which pod has to answer
//! a route, and nothing compared it with the router. So it drifted in the two
//! ways a hand-kept copy does: #3451 moved seven airway routes to `FleetOk`
//! and pinned four by name, and the table went on listing the whole nest as
//! one `ide-only` wildcard; and `/world-model/events` stayed `ide-only` here
//! after its mount became `route_fleet`. A harness reading a stale role
//! asserts the wrong thing about the product, or nothing.
//!
//! What is pinned:
//!
//! - **No row contradicts the code.** A row naming a method + path `oxy-app`
//!   declares must carry the declared role.
//! - **The airway and analytics rows are those routers' declarations,
//!   exactly** — both directions, against `agentic_http::airway_router_roles()`
//!   and `agentic_http::router_roles()`. The two nests where a missing row is a
//!   failure, because they are the ones that were rebuilt row by row.
//!
//! What is not: completeness of the rest. The table has rows for about two
//! thirds of what `route_declarations()` returns, and a route added elsewhere
//! fails nothing here. Closing that means writing a bucket and a note for
//! every missing route, which is a pass over the harness and not this test.
//!
//! Rows are matched to declarations by exact method + path, not by running
//! `classify` over a made-up concrete path: the table's rows ARE declaration
//! tuples (its header says where they come from), and substituting segments
//! lets a more specific sibling answer for the row being checked.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use oxy_shared::fleet_role::RouteRoleDecl;

/// Where `oxy-app` mounts the airway router, as its declarations spell it.
const AIRWAY_NEST: &str = "/api/{workspace_id}/agentic-airway";
/// And the analytics router.
const ANALYTICS_NEST: &str = "/api/{workspace_id}/analytics";

/// Rows naming a method + path that `oxy-app` does not declare, so the role
/// check has nothing to hold them to: the org, team and invitation trees and
/// onboarding (declared by `oxy-api-tenancy` and mounted by `oxy-server`),
/// source uploads and, since 2026-11-11, the `/airway-pipelines` listing
/// (`oxy-api-airway`), the custom-app routes (`oxy-api-custom-apps`: the
/// serve route and its function entry on the outer router, and `/apps/mine` and the
/// `/customer-apps` console on the api seam), since 2026-11-12 the org's Slack
/// install and installation (`oxy-api-slack`), the world-model app's live
/// feed, foot traffic and competitors, and the six `/semantic/world-model*`
/// graph routes (`oxy-api-world-model`, the graph since 2026-11-12), since
/// 2026-11-13 the four legacy `/api-keys` rows and since 2026-11-15 `/logout`
/// (`oxy-api-identity`), and a handful of
/// workspace routes that have since been removed or re-nested. Minus four when the
/// three handler-less `/events*` rows and the deleted `onboarding/reset` went, and
/// two more with `onboarding/demo` and `onboarding/new` (no workspace without a
/// repository). Plus two on 2026-11-14 when the workspace-preview routes left
/// for `oxy-api-previews` (`/previews` and `/previews/refresh`; their
/// declarations are that crate's now). Plus fourteen on 2026-11-15 when the
/// metric tree, `/semantic/monitors` and the anomaly inbox left for
/// `oxy-api-metric-monitoring` (the table's eight `/semantic/metric-tree*`, five
/// `/semantic/anomalies*` and one `/semantic/monitors` rows; it has none for
/// `preview`, `baseline` or `projection`), whose declarations are that crate's.
/// Plus six the same day when the observability console left for
/// `oxy-api-observability` (`/traces`, `/metrics` and `/execution-analytics`,
/// each the prefix and its `{*rest}`, the rows `nest_all` used to declare).
/// Plus three the same day when the camera list and the weather
/// (`/world-model/cameras`, `/world-model/weather/{layer}/{z}/{x}/{y}`,
/// `/world-model/weather/current`) folded into `oxy-api-world-model`, and
/// eight when the automation listing (`/procedures`, `/automations`, each with
/// `/{path_b64}`) and the four `/agentic-schedules*` rows left for
/// `oxy-api-automations`, and nine when the workspace's databases (the five
/// `/databases*` rows) and secrets (the four `/secrets*` rows) left for
/// `oxy-api-workspace-config`. Plus three on 2026-11-16 when the org
/// subdomain's status (`/org-subdomain`), the logo (`/logo`) and the
/// partner-publish consent switch (`/orgs/{org_id}/partner-publish-consent`)
/// left for `oxy-api-tenancy` (read off the assertion), and one more when the
/// Looker listing (`/integrations/looker`) left for `oxy-api-workspace-config`,
/// and two when the staging branch compile (`/compile/staging` and its
/// `/status`) left for `oxy-api-previews`. Plus ten the same day (Wave B, read
/// off the assertion) when the conversation surface left for
/// `oxy-api-threads`: `/threads`, `/threads/bulk-delete`, `/threads/{id}`,
/// `/threads/{id}/stop`, `/agents`, `/artifacts/{id}`, `/charts/{file_path}`,
/// `/logs`, `/builder-availability` and `/results/files/{file_id}`. Plus eight
/// the same day (Wave C, read off the assertion) when the workspaces surface
/// left for `oxy-api-workspaces`: `/meta`, `/members`, `/members/{user_id}`,
/// `/oxy-access`, `/app-integrations`, and the org's `/orgs/{org_id}/workspaces`,
/// `/workspaces/{id}` and `/workspaces/{id}/rename`. Plus twelve the same day
/// (Wave D2, read off the assertion) when the semantic surface left for
/// `oxy-api-semantic`: `/sql/{pathb64}`, `/sql/query`, `/semantic`,
/// `/semantic/compile`, `/semantic/objects`, `/semantic/topic/{file_path_b64}`,
/// `/semantic/view/{file_path_b64}`, `/semantic/preagg-status`,
/// `/context-graph/sources`, `/revision`, `/revision/files` and
/// `/revision/files/content` (the table has no `/semantic/preagg-rebuild` row).
/// Plus two on 2026-11-18 (admin split PR 6, read off the assertion) when the
/// compile console (`/api/admin/compiles` and its `{*rest}`) left for
/// `oxy-api-previews`: `oxy-server` hands it in as an `AdminNest`, and
/// `route_declarations()` reads `oxy-app`'s own tree only.
/// Minus one on 2026-11-19 when `/builder-availability` was deleted with the
/// builder agent (its row went; no crate declares it now).
/// Plus two on 2026-11-19 (admin split PR 7, read off the assertion) when the
/// task fleet's console (`/api/admin/internal-jobs` and its `{*rest}`) left for
/// `oxy-api-admin`, handed in the same way.
/// Plus two on 2026-11-20 (admin split PR 9) when the tenant's billing
/// (`/api/orgs/{org_id}/billing` and its `{*rest}`, the rows `nest_all`
/// declared in `build_org_routes`) left for `oxy-api-billing`, which declares
/// them on the api seam. (The Stripe webhook has no row; the Billing queue's
/// routes sit under the console's `/api/admin` wildcard, which stayed.)
/// Plus one on 2026-11-21 when the QuickBooks connect
/// (`/api/{workspace_id}/integrations/quickbooks/authorize`, `route_fleet` in
/// `build_integration_routes`) left for `oxy-api-workspace-config`, which
/// declares it on the workspace seam. (The uniform connect and the two OAuth
/// callbacks, which left with it, have no rows.)
///
/// Plus one on 2026-12-23 when `/api/{workspace_id}/semantic/anomalies/backfill-forecasts`
/// got its row: `oxy-api-metric-monitoring` declares it, as it does its sibling anomaly
/// routes, which are counted here too.
///
/// A backlog with a number on it, not an exemption: a new row that matches no
/// declaration fails here, and so does forgetting to lower this after pruning
/// one — the role check must not be able to skip rows nobody counted.
const ROWS_OXY_APP_DOES_NOT_DECLARE: usize = 135;

/// Every spelling `RouteRole::as_str` produces.
const ROLES: [&str; 3] = ["fleet-ok", "ide-only", "worker-only"];
const BUCKETS: [&str; 5] = ["Now", "Fixture", "Destr", "Ext", "Struct"];
const METHODS: [&str; 6] = ["*", "GET", "POST", "PUT", "PATCH", "DELETE"];

/// One data row of the table, with the line it sits on for the messages.
struct Row {
    line: usize,
    method: String,
    path: String,
    role: String,
    bucket: String,
}

impl Row {
    fn route(&self) -> (String, String) {
        (self.method.clone(), self.path.clone())
    }
}

/// Every data row. Panics on a row that is not five tab-separated columns:
/// the script splits on tabs too, and would read a mangled row as a route with
/// an empty role rather than complain.
fn table() -> Vec<Row> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fleet-routes.tsv");
    let src =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    src.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|(i, l)| {
            let cols: Vec<&str> = l.split('\t').collect();
            assert_eq!(
                cols.len(),
                5,
                "fleet-routes.tsv:{}: expected method, path, role, bucket, notes \
                 separated by tabs, got {} column(s)",
                i + 1,
                cols.len()
            );
            Row {
                line: i + 1,
                method: cols[0].to_string(),
                path: cols[1].to_string(),
                role: cols[2].to_string(),
                bucket: cols[3].to_string(),
            }
        })
        .collect()
}

/// `(method, path) -> role` for every route `oxy-app` declares, both modes.
fn declared() -> BTreeMap<(String, String), &'static str> {
    oxy_server::router::route_declarations()
        .into_iter()
        .map(|(method, path, role)| ((method.to_string(), path), role.as_str()))
        .collect()
}

#[test]
fn every_row_is_one_the_script_can_read() {
    let rows = table();
    // The script refuses a table under 180 rows as truncated (200 until the IDE
    // removal deleted ~40 routes and their rows, 2026-11-09).
    assert!(rows.len() >= 180, "only {} rows parsed", rows.len());

    let mut seen = BTreeSet::new();
    for row in &rows {
        let at = format!("fleet-routes.tsv:{}", row.line);
        assert!(
            METHODS.contains(&row.method.as_str()),
            "{at}: method {:?}",
            row.method
        );
        assert!(
            row.path.starts_with('/'),
            "{at}: path {:?} is not absolute",
            row.path
        );
        assert!(
            ROLES.contains(&row.role.as_str()),
            "{at}: role {:?} is none of {ROLES:?}",
            row.role
        );
        assert!(
            BUCKETS.contains(&row.bucket.as_str()),
            "{at}: bucket {:?} is none of {BUCKETS:?} — the coverage report \
             would drop the row from every total",
            row.bucket
        );
        assert!(
            seen.insert(row.route()),
            "{at}: {} {} is listed twice",
            row.method,
            row.path
        );
    }
}

#[test]
fn no_row_contradicts_the_role_the_code_declares() {
    let declared = declared();
    // 60, not 200: oxy-app declared 200 until the custom-app agent ask's
    // two routes left for oxy-api-custom-apps (2026-11-14), and 134 since the
    // seventeen metric-tree, monitor and anomaly routes left for
    // oxy-api-metric-monitoring (2026-11-15), and 128 since the observability
    // console's six nest declarations left for oxy-api-observability the same
    // day (read off this assertion), and 117 after the camera list and the
    // weather (3, oxy-api-world-model) and the automation listing and the
    // schedules (8, oxy-api-automations) left the same day (read off this
    // assertion too), and 108 after the workspace's databases and secrets (9,
    // oxy-api-workspace-config) followed (read off it again), and 106 after
    // the two public webhook receivers (GitHub to oxy-api-github, Toast to
    // oxy-api-world-model; 107 between them) left the same day, both read off
    // it, both rows the table never had; and 100 on 2026-11-16 (read off
    // it) after the core routes' Wave A moved the tenancy leaves (3), the
    // Looker listing (1) and the staging branch compile (2) out (103 and 102
    // between them, by arithmetic: the floor did not trip there), floor
    // `> 100` -> `> 80`; 95 after `/_catalog` and the four health probes left
    // for `oxy-server` the same day (read off it with the floor raised); 85
    // after Wave B's ten workspace routes (threads, agents, logs, builder
    // availability, artifacts, charts, result files) left for
    // oxy-api-threads the same day (read off it with the floor raised), and 80
    // when org chat's five `/chat/channels*` rows followed it out of the global
    // tree (read off it, floor `> 80` -> `> 60`; the table has no chat rows);
    // Wave C's eight (the workspaces surface's five workspace routes and three
    // org routes, to `oxy-api-workspaces`) left the same day without tripping
    // the floor, so no count was read off it; 59 after Wave D2's thirteen
    // semantic routes left for `oxy-api-semantic` (read off it, floor `> 60`
    // -> `> 40`);
    // every decomposition step moves more out. The floor guards against an empty
    // table, not a count.
    assert!(
        declared.len() > 40,
        "route_declarations() returned {} routes — the comparison below would \
         be checking next to nothing",
        declared.len()
    );

    let mut wrong = Vec::new();
    let mut not_declared = Vec::new();
    for row in table() {
        match declared.get(&row.route()) {
            Some(role) if *role == row.role => {}
            Some(role) => wrong.push(format!(
                "fleet-routes.tsv:{}: {} {} is `{}` in the table and `{role}` in the code",
                row.line, row.method, row.path, row.role
            )),
            None => not_declared.push(format!("{} {}", row.method, row.path)),
        }
    }

    assert!(
        wrong.is_empty(),
        "the table states a role the code does not declare. The code is the \
         authority — fix the row (and its note, if the note explains the old \
         role):\n{}",
        wrong.join("\n")
    );
    assert_eq!(
        not_declared.len(),
        ROWS_OXY_APP_DOES_NOT_DECLARE,
        "rows naming a method + path oxy-app does not declare changed from \
         {ROWS_OXY_APP_DOES_NOT_DECLARE}. A new one is a typo, a route that \
         moved to a surface crate, or one that was removed — the role check \
         cannot see any of the three. Fix the row, or change the count with \
         the reason. Currently undeclared:\n{}",
        not_declared.join("\n")
    );
}

/// The rows under `nest` are `decls` mounted there — both directions.
fn assert_rows_are_exactly(nest: &str, decls: &[RouteRoleDecl], declared_by: &str) {
    let in_code: BTreeSet<(String, String, String)> = decls
        .iter()
        .map(|d| {
            (
                d.method.to_string(),
                format!("{nest}{}", d.path),
                d.role.as_str().to_string(),
            )
        })
        .collect();
    assert!(
        in_code.len() > 1,
        "{declared_by} declares {} route(s) — nothing to compare",
        in_code.len()
    );

    let under = format!("{nest}/");
    let in_table: BTreeSet<(String, String, String)> = table()
        .into_iter()
        .filter(|row| row.path.starts_with(&under))
        .map(|row| (row.method, row.path, row.role))
        .collect();

    let missing: Vec<_> = in_code.difference(&in_table).collect();
    let stale: Vec<_> = in_table.difference(&in_code).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "scripts/fleet-routes.tsv and {declared_by} disagree about {nest}.\n\
         declared, with no matching row (add it, with a bucket and a note): {missing:#?}\n\
         rows matching no declaration (the route's method, path or role changed): {stale:#?}"
    );
}

#[test]
fn the_airway_rows_are_exactly_the_airway_declarations() {
    assert_rows_are_exactly(
        AIRWAY_NEST,
        agentic_http::airway_router_roles(),
        "agentic_http::airway_router_roles()",
    );
}

/// The second nest rebuilt row by row: three coordinator reads and the
/// thinking-mode save left the `/analytics` wildcard, and four routes were
/// pinned by name. `fleet-assert.sh` replays a case with the ide down by the
/// role of ITS row, so a read still filed under the wildcard would be reported
/// as an IdeOnly route answering from a replica.
#[test]
fn the_analytics_rows_are_exactly_the_analytics_declarations() {
    assert_rows_are_exactly(
        ANALYTICS_NEST,
        agentic_http::router_roles(),
        "agentic_http::router_roles()",
    );
}
