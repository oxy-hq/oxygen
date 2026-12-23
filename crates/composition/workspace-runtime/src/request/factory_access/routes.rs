//! Which workspace routes are the Factory's, and which are a customer's.
//!
//! Every route under `/api/{workspace_id}/…` is on one of the two lists below, and
//! `oxy-route-catalog`'s `factory_routes` test fails when one is on neither or an
//! entry names no route — so a new route is a decision made here, not a default.
//! At runtime a route that is on neither list is treated as the Factory's
//! ([`surface_of`]): refusing a customer a page is recoverable, handing a customer
//! the IDE is not.
//!
//! **What the line is.** A route is the Factory's when its job is to author or
//! operate the workspace's definitions: the working copy and git, compile, modeling,
//! the semantic layer's editing tools, pipeline and schedule management, tests,
//! databases and integrations setup, secrets, observability, the camera fleet, the
//! world model's exploration tools, onboarding setup, and the working copy's git state
//! and config status. A route is a customer's when a surface a customer reaches calls
//! it: the shell (what the workspace is, its members and API keys), chat and its runs, viewing and running automations and
//! pipelines, the launcher's readiness reads, the world model's
//! graph (the home's preview and the read-only page), what a custom app reads live (the
//! order feed and store weather), and running a query. Reading
//! is not the test — `GET /secrets` is the Factory's, `POST /sql/query` is a
//! customer's — what the route is *for* is.
//!
//! **Not in the table, so not gated here:**
//!
//! - everything outside `/api/{workspace_id}/…`: the custom-app serving and data plane
//!   (`/customer-apps`, `/projects/{id}/shell-context`), notifications, the user's own
//!   settings, orgs. They never passed through the workspace middleware.
//! - the **external API** (`/external/api/{workspace_id}/…`): a curated surface that
//!   is the customer's programmatic access by design, so [`super::gate`] lets all of it
//!   through whatever it is called.
//! - `/api/{workspace_id}/previews/…`: mounted beside this tree, already staff-only
//!   (`Action::WorkspacePreview`).
//!
//! **Why wildcard entries exist only on the Factory list.** `{*rest}` claims every
//! route under a prefix, so a new route there is the Factory's until someone says
//! otherwise — the safe direction. The customer list names routes exactly, so nothing
//! becomes a customer's by being added next to one.
//!
//! Paths are relative to the workspace root, which is what the workspace middleware
//! sees. A method of `"*"` matches any; an exact method beats it on the same path.

use oxy_shared::fleet_role::{pattern_matches, specificity};

/// Which side of the line a route is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// Authors or operates the workspace: refused to anyone who may not use the
    /// Factory here.
    Factory,
    /// Serves a customer surface: open to everyone with access to the workspace.
    Customer,
}

/// What the lists say about one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Listed(Surface),
    /// On neither list.
    Unlisted,
    /// The most specific entry on each list ties — a table bug the catalog test
    /// reports, resolved at runtime as the Factory's.
    Ambiguous,
}

/// The Factory routes that **check a compile** — queue a staging compile of a branch,
/// and read where it stands — which the gate also opens to a caller the model admits
/// for `Action::CompileCheck` ([`super::gate`]). Exact (method, path) pairs, no
/// wildcard: a route is added here by name, never by sitting under a prefix.
///
/// Both stay on the Factory list (`/compile/{*rest}`) — moving them to the customer
/// list would open them to every member. For a person `CompileCheck` is `FactoryUse`
/// AND editing, so this admits no person the Factory refuses; the one caller it adds
/// is the org's service account acting through a CI run token, the customer CI
/// compile gate (`oxyc compile`; open question 2 of `internal-docs/oxy-cli-to-oxyc.md`).
pub const COMPILE_CHECK: &[(&str, &str)] = &[
    ("POST", "/compile/staging"),
    ("GET", "/compile/staging/status"),
];

/// Whether `method path` is one of the [`COMPILE_CHECK`] pairs, exactly.
pub fn checks_a_compile(method: &str, path: &str) -> bool {
    COMPILE_CHECK.iter().any(|&(m, p)| m == method && p == path)
}

/// Routes a customer's surfaces call. Exact patterns only — see the module doc.
pub const CUSTOMER: &[(&str, &str)] = &[
    // ── The shell, on every page ──────────────────────────────────────────────
    // `/meta` carries `factory_access`, which is how the rail knows.
    ("GET", "/meta"),
    ("GET", "/logo"),
    ("GET", "/org-subdomain"),
    // Settings the customer's own officers reach: the activity log, who is in the
    // workspace, the tokens that reach it, and the Oxy-access lockdown switch.
    ("GET", "/logs"),
    ("*", "/oxy-access"),
    ("GET", "/members"),
    ("PUT", "/members/{user_id}"),
    ("DELETE", "/members/{user_id}"),
    ("GET", "/api-tokens"),
    // ── Custom apps ───────────────────────────────────────────────────────────
    ("GET", "/custom-apps"),
    ("POST", "/custom-apps/{app_id}/secrets"),
    // ── The launcher's readiness reads ────────────────────────────────────────
    ("GET", "/agents"),
    ("GET", "/databases"),
    ("GET", "/app-integrations"),
    // Connecting the customer's own accounts (a QuickBooks or other OAuth link).
    ("POST", "/integrations/oauth/{provider}/authorize"),
    ("POST", "/integrations/quickbooks/authorize"),
    // ── Chat ──────────────────────────────────────────────────────────────────
    ("*", "/threads"),
    ("*", "/threads/bulk-delete"),
    ("*", "/threads/{id}"),
    ("*", "/threads/{id}/stop"),
    ("POST", "/analytics/runs"),
    ("POST", "/analytics/runs/{id}/answer"),
    ("POST", "/analytics/runs/{id}/cancel"),
    ("GET", "/analytics/runs/{id}/events"),
    // The pages of a react answer's table, read with its events.
    ("GET", "/analytics/runs/{id}/results/{result_id}"),
    // Mobile ask: "tell me when this is answered" on the caller's own run.
    ("POST", "/analytics/runs/{id}/notify"),
    // Evals run the agents the way chat does (`oxyc evals run`), so whoever
    // may start an agent run may start one and read it back.
    ("POST", "/evals/runs"),
    ("GET", "/evals/runs/{run_id}"),
    ("PATCH", "/analytics/runs/{id}/thinking_mode"),
    ("GET", "/analytics/threads/{thread_id}/run"),
    ("GET", "/analytics/threads/{thread_id}/runs"),
    // What a thread shows: its artifacts, charts and result files.
    ("GET", "/artifacts/{id}"),
    ("GET", "/charts/{file_path}"),
    ("GET", "/results/files/{file_id}"),
    ("DELETE", "/results/files/{file_id}"),
    // ── Viewing and running automations ───────────────────────────────────────
    // The list and the single definition are served from the compile boundary so
    // the customer nav renders on any replica; running one and reading its runs is
    // what chat's automation picker and the automation page do.
    ("GET", "/automations"),
    ("GET", "/automations/{path_b64}"),
    ("GET", "/procedures"),
    ("GET", "/procedures/{path_b64}"),
    ("GET", "/agentic-automations/files"),
    ("GET", "/agentic-automations/files/{path_b64}"),
    ("GET", "/agentic-automations/runs"),
    ("POST", "/agentic-automations/runs"),
    ("GET", "/agentic-automations/runs/{id}"),
    ("POST", "/agentic-automations/runs/{id}/cancel"),
    ("GET", "/agentic-automations/runs/{id}/events"),
    ("GET", "/agentic-automations/threads/{thread_id}/run"),
    ("GET", "/agentic-workflows/files"),
    ("GET", "/agentic-workflows/files/{path_b64}"),
    ("GET", "/agentic-workflows/runs"),
    ("POST", "/agentic-workflows/runs"),
    ("GET", "/agentic-workflows/runs/{id}"),
    ("POST", "/agentic-workflows/runs/{id}/cancel"),
    ("GET", "/agentic-workflows/runs/{id}/events"),
    ("GET", "/agentic-workflows/threads/{thread_id}/run"),
    // ── Viewing pipelines and their schedules (managing them is the Factory's) ─
    ("GET", "/airway-pipelines"),
    ("GET", "/agentic-airway/runs"),
    ("GET", "/agentic-airway/runs/{id}/events"),
    ("GET", "/agentic-schedules"),
    ("GET", "/agentic-schedules/{id}"),
    // ── Asking the data a question ────────────────────────────────────────────
    ("POST", "/sql/query"),
    ("POST", "/semantic"),
    ("POST", "/semantic/compile"),
    ("GET", "/semantic/preagg-status"),
    ("GET", "/semantic/anomalies"),
    ("POST", "/semantic/anomalies/status"),
    ("POST", "/semantic/anomalies/{anomaly_id}/status"),
    ("POST", "/semantic/anomalies/{anomaly_id}/explain"),
    // ── The world model, read-only ────────────────────────────────────────────
    // The entities, their measures and how they connect: the home's preview card
    // and the read-only world model page. Only the graph itself — instance lookups,
    // filter counts and breakdowns stay the Factory's, and so does every write (the
    // model is `.world-model.yml` and the views, written through `/files`).
    ("GET", "/semantic/world-model"),
    // ── What a custom app reads live ──────────────────────────────────────────
    // A custom app calls these on its viewer's session, so a plain member has to
    // reach them: the order feed and the store weather on a live operations screen.
    // Every other route under `/world-model` stays the Factory's.
    ("GET", "/world-model/events"),
    ("POST", "/world-model/weather/current"),
];

/// Routes that author or operate the workspace. `{*rest}` entries claim a whole
/// prefix; an exact [`CUSTOMER`] entry beneath one still wins for its own path.
pub const FACTORY: &[(&str, &str)] = &[
    // ── Compile, simulations ──────────────────────────────────────────────────
    ("*", "/compile/{*rest}"),
    ("*", "/simulations"),
    ("*", "/simulations/{*rest}"),
    ("*", "/sql/{pathb64}"),
    // ── The semantic layer's editing and operating tools ──────────────────────
    ("GET", "/semantic/objects"),
    // The Context Graph page, a back-office view of the compiled workspace.
    ("GET", "/context-graph/sources"),
    // The served revision's git facts (the top bar) and its read-only files.
    ("GET", "/revision"),
    ("GET", "/revision/files"),
    ("GET", "/revision/files/content"),
    ("*", "/semantic/topic/{file_path_b64}"),
    ("*", "/semantic/view/{file_path_b64}"),
    ("*", "/semantic/preagg-rebuild"),
    ("*", "/semantic/anomalies/scan"),
    ("*", "/semantic/anomalies/backfill-forecasts"),
    ("*", "/semantic/anomalies/preview"),
    ("*", "/semantic/monitors"),
    // The World Model panel's "compared to peers".
    ("*", "/semantic/cohort"),
    ("*", "/semantic/metric-tree"),
    ("*", "/semantic/metric-tree/{*rest}"),
    ("*", "/semantic/world-model"),
    ("*", "/semantic/world-model/{*rest}"),
    // ── Experiments: designed, priced, run and reported in the Factory (#3662) ─
    ("*", "/experiments"),
    ("*", "/experiments/{*rest}"),
    // ── Airdynamic: ingest, rescore and the read routes (plan S15) ────────────
    // The Factory's by the safe default: a producer posting forecasts and an admin
    // rescoring operate the workspace's model, and the reads (`…/worlds`, `…/scores`,
    // `…/coverage`, `…/checks`) are covered too, so a member without Factory access is
    // refused them. A read a customer surface needs gets an exact `CUSTOMER` entry
    // beneath this.
    ("*", "/airdynamic/{*rest}"),
    // ── Pipelines, schedules and runs: management and operations ──────────────
    ("*", "/airway-pipelines/{*rest}"),
    ("*", "/agentic-airway/{*rest}"),
    ("*", "/agentic-schedules"),
    ("*", "/agentic-schedules/{*rest}"),
    ("*", "/analytics/coordinator/{*rest}"),
    // ── Databases, integrations, secrets: setup that writes config ────────────
    ("*", "/databases/{*rest}"),
    ("*", "/integrations/{*rest}"),
    ("*", "/secrets"),
    ("*", "/secrets/{*rest}"),
    // Sharing a workspace secret with custom apps: Settings → Secrets, beside
    // the routes above.
    ("*", "/shared-secrets"),
    ("*", "/shared-secrets/{*rest}"),
    // ── Onboarding and setup ──────────────────────────────────────────────────
    ("*", "/onboarding/{*rest}"),
    // The setup checks: the Factory's setup wizard and the launcher's "Finish
    // setup" rows, which only staff are shown.
    ("GET", "/onboarding-readiness"),
    ("*", "/source-uploads/{*rest}"),
    // ── Observability ─────────────────────────────────────────────────────────
    ("*", "/traces"),
    ("*", "/traces/{*rest}"),
    ("*", "/metrics/{*rest}"),
    ("*", "/execution-analytics/{*rest}"),
    // ── The camera fleet and the world model ──────────────────────────────────
    ("*", "/cameras"),
    ("*", "/cameras/{*rest}"),
    ("*", "/camera-packs"),
    ("*", "/camera-packs/{*rest}"),
    ("*", "/fleet/{*rest}"),
    ("*", "/world-model/{*rest}"),
];

/// How `method path` is listed. `path` is relative to the workspace root and may
/// carry a trailing slash.
pub fn resolve(method: &str, path: &str) -> Resolution {
    // A HEAD is answered by the GET handler, so it is on the GET route's side.
    let method = if method == "HEAD" { "GET" } else { method };
    let path = match path.trim_end_matches('/') {
        "" => "/",
        trimmed => trimmed,
    };
    let best = |list: &[(&str, &str)]| {
        list.iter()
            .filter(|(m, pattern)| (*m == "*" || *m == method) && pattern_matches(pattern, path))
            .map(|(m, pattern)| specificity(m, pattern))
            .max()
    };
    match (best(CUSTOMER), best(FACTORY)) {
        (None, None) => Resolution::Unlisted,
        (Some(_), None) => Resolution::Listed(Surface::Customer),
        (None, Some(_)) => Resolution::Listed(Surface::Factory),
        (Some(c), Some(f)) if c > f => Resolution::Listed(Surface::Customer),
        (Some(c), Some(f)) if f > c => Resolution::Listed(Surface::Factory),
        (Some(_), Some(_)) => Resolution::Ambiguous,
    }
}

/// The side a request is treated as being on: the table's answer, and the Factory
/// for anything the table does not settle.
pub fn surface_of(method: &str, path: &str) -> Surface {
    match resolve(method, path) {
        Resolution::Listed(surface) => surface,
        Resolution::Unlisted | Resolution::Ambiguous => Surface::Factory,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The compile check is two exact pairs that stay the Factory's: listed there,
    /// so every other caller still meets the Factory decision, and matched exactly,
    /// so a sibling route or another method is not opened by sitting next to them.
    #[test]
    fn the_compile_check_routes_are_two_exact_factory_pairs() {
        for &(method, path) in COMPILE_CHECK {
            assert_eq!(
                resolve(method, path),
                Resolution::Listed(Surface::Factory),
                "{method} {path}"
            );
            assert!(checks_a_compile(method, path), "{method} {path}");
        }
        for (method, path) in [
            ("GET", "/compile/staging"),
            ("POST", "/compile/staging/status"),
            ("POST", "/compile"),
            ("POST", "/compile/staging/other"),
            ("POST", "/semantic/compile"),
            ("PUT", "/secrets/abc"),
        ] {
            assert!(!checks_a_compile(method, path), "{method} {path}");
        }
    }

    #[test]
    fn authoring_routes_are_the_factorys_and_chat_is_a_customers() {
        for (method, path) in [
            ("POST", "/compile/staging"),
            ("PUT", "/secrets/abc"),
            ("GET", "/semantic/objects"),
            ("DELETE", "/agentic-schedules/abc"),
            ("POST", "/world-model/competitors"),
            ("GET", "/cameras/abc/preview/hls/a/b/c.m3u8"),
            // The shell asks for these only for a Factory user.
            ("GET", "/onboarding-readiness"),
            ("GET", "/onboarding/github-setup"),
        ] {
            assert_eq!(
                resolve(method, path),
                Resolution::Listed(Surface::Factory),
                "{method} {path}"
            );
        }
        for (method, path) in [
            ("GET", "/meta"),
            ("GET", "/threads"),
            ("POST", "/threads/abc/stop"),
            ("POST", "/analytics/runs"),
            ("GET", "/databases"),
            ("GET", "/agentic-schedules/abc"),
            ("POST", "/sql/query"),
            ("GET", "/custom-apps"),
            ("GET", "/semantic/world-model"),
            ("GET", "/world-model/events"),
            ("POST", "/world-model/weather/current"),
        ] {
            assert_eq!(
                resolve(method, path),
                Resolution::Listed(Surface::Customer),
                "{method} {path}"
            );
        }
    }

    /// A customer reads the world model's graph; everything else under it, and any
    /// other verb on the graph's own path, stays the Factory's.
    #[test]
    fn a_customer_reads_the_world_model_graph_and_nothing_else_of_it() {
        assert_eq!(
            surface_of("GET", "/semantic/world-model"),
            Surface::Customer
        );
        assert_eq!(
            surface_of("HEAD", "/semantic/world-model"),
            Surface::Customer
        );
        for (method, path) in [
            ("POST", "/semantic/world-model"),
            ("GET", "/semantic/world-model/instances"),
            ("GET", "/semantic/world-model/filter-instances"),
            ("POST", "/semantic/world-model/filter-counts"),
            ("GET", "/semantic/world-model/instance-detail"),
            ("GET", "/semantic/world-model/measure-breakdown"),
        ] {
            assert_eq!(
                surface_of(method, path),
                Surface::Factory,
                "{method} {path}"
            );
        }
    }

    /// A custom app runs on its viewer's session, so what it reads live is a customer's
    /// under a prefix that stays the Factory's. An exact entry beats `{*rest}` for its
    /// own path and verb, and for nothing beside them.
    #[test]
    fn a_custom_app_reads_the_live_feed_and_the_weather_and_nothing_else_of_the_prefix() {
        for (method, path) in [
            ("GET", "/world-model/events"),
            ("HEAD", "/world-model/events"),
            ("POST", "/world-model/weather/current"),
        ] {
            assert_eq!(
                surface_of(method, path),
                Surface::Customer,
                "{method} {path}"
            );
        }
        for (method, path) in [
            ("POST", "/world-model/events"),
            ("GET", "/world-model/weather/current"),
            ("GET", "/world-model/weather/precipitation/1/2/3"),
            ("GET", "/world-model/cameras"),
            ("POST", "/world-model/competitors"),
            ("POST", "/world-model/foot-traffic/current"),
        ] {
            assert_eq!(
                surface_of(method, path),
                Surface::Factory,
                "{method} {path}"
            );
        }
    }

    /// `sql/query` is a literal and `sql/{pathb64}` a parameter: the literal wins, so
    /// running a query is the customer's and running a `.sql` file is not.
    #[test]
    fn a_literal_segment_beats_a_parameter_on_the_same_path() {
        assert_eq!(surface_of("POST", "/sql/query"), Surface::Customer);
        assert_eq!(surface_of("POST", "/sql/queries/abc"), Surface::Factory);
        assert_eq!(surface_of("POST", "/sql/abc"), Surface::Factory);
    }

    #[test]
    fn what_is_on_neither_list_is_treated_as_the_factorys() {
        assert_eq!(
            resolve("GET", "/a-route-nobody-classified"),
            Resolution::Unlisted
        );
        assert_eq!(
            surface_of("GET", "/a-route-nobody-classified"),
            Surface::Factory
        );
    }

    #[test]
    fn a_head_request_is_on_the_side_of_its_get_route() {
        assert_eq!(surface_of("HEAD", "/threads"), Surface::Customer);
        assert_eq!(surface_of("HEAD", "/secrets/abc"), Surface::Factory);
        assert_eq!(surface_of("HEAD", "/databases"), Surface::Customer);
    }

    #[test]
    fn a_trailing_slash_does_not_change_the_answer() {
        assert_eq!(surface_of("GET", "/threads/"), Surface::Customer);
        assert_eq!(surface_of("GET", "/secrets/"), Surface::Factory);
    }

    #[test]
    fn no_customer_entry_is_a_wildcard() {
        for (method, pattern) in CUSTOMER {
            assert!(
                !pattern.contains("{*"),
                "{method} {pattern}: a customer route is named exactly, never by prefix"
            );
        }
    }

    #[test]
    fn no_entry_is_listed_twice() {
        let mut seen = std::collections::HashSet::new();
        for entry in CUSTOMER.iter().chain(FACTORY) {
            assert!(seen.insert(*entry), "{entry:?} is listed twice");
        }
    }
}
