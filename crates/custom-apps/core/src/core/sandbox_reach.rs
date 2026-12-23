//! The route allow-list for a credential whose grants name **apps**: the
//! tables and the serve tree's half. The `/api` half, the middleware, is
//! `oxy-app`'s `server::api::middlewares::app_grant_scope`.
//!
//! One module, a table per grant kind (sandbox agent credential design §3.1).
//! It holds the `app_sandbox` table, [`SANDBOX_ALLOWED`]: the sandbox loop as
//! exact `(method, path shape)` pairs. A sandbox agent token (`oxy_sbx_`) is
//! answered `404` on every other route of the trees this is mounted on, the
//! answer an out-of-scope App Operator gets, so it cannot learn which ids
//! exist.
//!
//! Two halves, because the loop's routes live on two trees:
//!
//! - `app_grant_scope_middleware` (in `oxy-app`'s
//!   `server::api::middlewares::app_grant_scope`) sits in `api_auth_layers`, after
//!   authentication, and reads the request's `CredentialContext`.
//! - [`serve_tree_refuses`] is asked first in `serve_dispatch`, BEFORE
//!   authentication, so it keys on the presented `oxy_sbx_` prefix. It admits
//!   `/fn` and the sandbox's own page (document, assets, `__oxy/*`, beacon).
//!
//! Both only refuse. A shape is matched segment for segment, never by prefix,
//! so `/customer-apps/{id}/secrets/{key}/value` cannot ride on the shape of
//! the delete beside it. Whether the environment a route names is one the
//! token created is the handler's check (§3.3), which needs the database.
//!
//! **Staging adds no route.** A token granted an app's staging uses the rows
//! of [`SANDBOX_ALLOWED`] with `staging` where it named a sandbox, and F1 with
//! `X-Oxy-App-Env: staging`, and so does loading the page. The serve tree's
//! half is asked before the token is known, so it admits the header by shape —
//! a sandbox's name, or `staging` — and whether **this** token was granted that
//! app's staging is decided once it is: the credential's own grant, then
//! oxy-authz (`oxy_custom_apps::agent::holds_staging`,
//! `custom_apps_functions::agent_gate`; for the page,
//! `oxy_custom_apps::non_production::may_open_environment`). A token minted
//! without staging is answered the same `404`, by that gate.
//!
//! `/logs` is on the public router, where no fence is mounted: it admits the
//! token at authentication and every other public route refuses it there
//! ([`PUBLIC_ROUTES`]).

use http::{HeaderMap, Method};
use oxy_shared::custom_app_environment::AppEnvironment;
use uuid::Uuid;

/// One row of an allow-list: a method and an exact path shape, as the `/api`
/// tree sees it (no `/api` prefix).
///
/// `{id}` must be an app the token is granted. Any other `{…}` segment is one
/// non-empty segment.
pub struct Allowed {
    /// The row's name in the design's table (§1).
    pub row: &'static str,
    pub method: &'static str,
    pub shape: &'static str,
}

const fn row(row: &'static str, method: &'static str, shape: &'static str) -> Allowed {
    Allowed { row, method, shape }
}

/// What an `app_sandbox` grant reaches on the `/api` tree: the sandbox loop.
/// §1's table as data, minus F1 (the serve tree) and L1 (the public router).
pub const SANDBOX_ALLOWED: &[Allowed] = &[
    row("A1", "GET", "/auth/token"),
    row("A2", "DELETE", "/auth/token"),
    row("E1", "GET", "/customer-apps/{id}/environments"),
    row("E2", "POST", "/customer-apps/{id}/environments"),
    row("E3", "GET", "/customer-apps/{id}/environments/{name}"),
    row("E3", "DELETE", "/customer-apps/{id}/environments/{name}"),
    // The OLTP schema diff of a sandbox against production: show's door.
    row("E3", "GET", "/customer-apps/{id}/environments/{name}/diff"),
    // Choose the modes of a sandbox's planes, and put planes back: the delete
    // door, so only a sandbox the token created.
    row(
        "E4",
        "PUT",
        "/customer-apps/{id}/environments/{name}/planes",
    ),
    row(
        "E5",
        "POST",
        "/customer-apps/{id}/environments/{name}/reset",
    ),
    // The live tail of a sandbox it created: what L1 reads, as it happens.
    // The handler asks what `/logs` asks (`custom_apps_tail::admission`).
    row("T1", "GET", "/customer-apps/{id}/environments/{name}/tail"),
    // The email and notifications a sandbox it created captured instead of
    // sending: the tail's door, for the same output read later.
    row(
        "T2",
        "GET",
        "/customer-apps/{id}/environments/{name}/outbox",
    ),
    row("P1", "POST", "/customer-apps/publish"),
    row("C1", "GET", "/customer-apps/{id}/functions"),
    row("C2", "POST", "/customer-apps/{id}/functions/{name}/runs"),
    row("C3", "GET", "/customer-apps/{id}/function-runs/{run_id}"),
    row(
        "R1",
        "GET",
        "/customer-apps/{id}/functions/{name}/invocations",
    ),
    row("R2", "GET", "/customer-apps/{id}/invocations"),
    row(
        "R3",
        "GET",
        "/customer-apps/{id}/invocations/{invocation_id}/held",
    ),
    // The call trace of one invocation, behind the same fences as `held`.
    row(
        "R4",
        "GET",
        "/customer-apps/{id}/invocations/{invocation_id}/calls",
    ),
    // Inbound mail of a sandbox it created: the address and the function that
    // takes it, a test delivery, the held messages with their release and
    // discard, the senders allowed beside the manifest's, and the list of every
    // message with what was done with it. Every handler admits the token to its own sandbox only
    // (`environment_scope::resolve`); a test delivery never goes to production.
    row("M1", "GET", "/customer-apps/{id}/mail"),
    row("M2", "POST", "/customer-apps/{id}/mail"),
    row("M3", "GET", "/customer-apps/{id}/mail/held"),
    row(
        "M4",
        "POST",
        "/customer-apps/{id}/mail/held/{mail_id}/release",
    ),
    row("M5", "DELETE", "/customer-apps/{id}/mail/held/{mail_id}"),
    row("M6", "POST", "/customer-apps/{id}/mail/senders"),
    row(
        "M7",
        "DELETE",
        "/customer-apps/{id}/mail/senders/{sender_id}",
    ),
    row("M8", "POST", "/customer-apps/{id}/mail/messages/search"),
    row("M9", "GET", "/customer-apps/{id}/mail/messages/{mail_id}"),
    row(
        "M10",
        "GET",
        "/customer-apps/{id}/mail/messages/{mail_id}/attachments/{n}",
    ),
    row(
        "M11",
        "POST",
        "/customer-apps/{id}/mail/messages/{mail_id}/run",
    ),
    row("M12", "GET", "/customer-apps/{id}/mail/counts"),
    row("M13", "POST", "/customer-apps/{id}/mail/senders/check"),
    row("S1", "POST", "/customer-apps/{id}/secrets"),
    row("S2", "DELETE", "/customer-apps/{id}/secrets/{key}"),
    row("S3", "GET", "/customer-apps/{id}/secrets"),
];

/// Every `/customer-apps/…` route of the **public** router, and whether it
/// admits a sandbox agent token. No fence is mounted there, so each states its
/// answer where it authenticates; a test holds this table to the routes that
/// exist, and another pins the call sites that say `Admit`.
pub const PUBLIC_ROUTES: &[(&str, bool)] = &[
    ("/customer-apps/{org_slug}/{app_slug}/logs", true),
    ("/customer-apps/{org_slug}/{app_slug}/errors", false),
    ("/customer-apps/{org_slug}/{app_slug}/invocations", false),
    // Session insights: recordings of people, and what a model wrote about
    // them. An app's admins read these; a sandbox agent does not.
    ("/customer-apps/{org_slug}/{app_slug}/replays", false),
    (
        "/customer-apps/{org_slug}/{app_slug}/replays/{recording_id}",
        false,
    ),
    ("/customer-apps/{org_slug}/{app_slug}/replays/live", false),
    ("/customer-apps/{org_slug}/{app_slug}/replays/facets", false),
    ("/customer-apps/{org_slug}/{app_slug}/forms", false),
    ("/customer-apps/{org_slug}/{app_slug}/forms/fields", false),
    ("/customer-apps/{org_slug}/{app_slug}/heatmap", false),
    (
        "/customer-apps/{org_slug}/{app_slug}/heatmap/screens",
        false,
    ),
    ("/customer-apps/{org_slug}/{app_slug}/insights/ai", false),
    ("/customer-apps/{org_slug}/{app_slug}/debug", false),
    ("/customer-apps/{org_slug}/{app_slug}/health", false),
    ("/customer-apps/health", false),
    ("/customer-apps/publish/oidc-exchange", false),
    ("/customer-apps/{project_id}/events", false),
    ("/customer-apps/{org_slug}/events/types", false),
    ("/customer-apps/{org_slug}/events/find", false),
    ("/customer-apps/{org_slug}/events/redeliver", false),
    ("/customer-apps/{org_slug}/events/replay", false),
    ("/customer-apps/{org_slug}/events/discard", false),
    ("/customer-apps/{org_slug}/events/purge", false),
    ("/customer-apps/{org_slug}/events/{event_id}", false),
    (
        "/customer-apps/{org_slug}/events/{event_id}/redeliver",
        false,
    ),
    ("/customer-apps/{org_slug}/{app_slug}/events/feed", false),
    ("/customer-apps/{org_slug}/{app_slug}/events/dead", false),
    ("/customer-apps/{org_slug}/{app_slug}/events/resync", false),
    (
        "/customer-apps/{org_slug}/{app_slug}/environments/{environment}/events",
        false,
    ),
];

/// Whether `path` is exactly `shape`. `Some(app)` carries the id the path
/// names where the shape has `{id}`.
fn match_shape(shape: &str, path: &str) -> Option<Option<Uuid>> {
    let mut app = None;
    let mut want = shape.split('/');
    let mut got = path.split('/');
    loop {
        match (want.next(), got.next()) {
            (None, None) => return Some(app),
            (Some("{id}"), Some(segment)) => app = Some(Uuid::parse_str(segment).ok()?),
            (Some(wanted), Some(segment)) if wanted.starts_with('{') => {
                if segment.is_empty() {
                    return None;
                }
            }
            (Some(wanted), Some(segment)) if wanted == segment => {}
            _ => return None,
        }
    }
}

/// Whether the sandbox table admits `method path`, for a token granted the
/// apps `granted` answers true for.
pub fn sandbox_admits(method: &Method, path: &str, granted: impl Fn(Uuid) -> bool) -> bool {
    SANDBOX_ALLOWED.iter().any(|allowed| {
        allowed.method == method.as_str()
            && match match_shape(allowed.shape, path) {
                Some(Some(app)) => granted(app),
                Some(None) => true,
                None => false,
            }
    })
}

/// The serve tree's half: whether a request presenting a sandbox agent token
/// is refused there. `path` is `serve_dispatch`'s `{*path}` capture,
/// `<org>/<app>/<rest>`.
///
/// Asked before authentication, so it reads the presented prefix and nothing
/// from the database. `false` for every other credential.
pub fn serve_tree_refuses(
    (method, path): (&Method, &str),
    headers: &HeaderMap,
    hosts: &oxy_shared::hosts::HostsConfig,
) -> bool {
    oxy_shared::token_shape::presents_sandbox_agent(headers)
        && !serve_tree_admits((method, path), headers, hosts)
}

/// What a sandbox agent token reaches on the serve tree, and nothing else: on
/// the product host, with a `dev-*` sandbox, or `staging`, named in
/// `X-Oxy-App-Env`,
///
/// - F1: `POST <org>/<app>/fn/<name>`, a function call;
/// - the sandbox's page: `GET`/`HEAD <org>/<app>/<rest>` — the document, its
///   assets, and the reserved `__oxy/*` names (`build`, `sw.js`, the manifest) —
///   with `<rest>` empty for the document at the app's root;
/// - `POST <org>/<app>/__oxy/beacon`, the page's own telemetry batch.
///
/// A `GET` of `fn/<name>` is not a page: it stays refused, as it always was.
/// So does the legacy `<uuid>/…` form, whose redirect never admitted the
/// token. An app or org subdomain is refused whatever it asks: its host label
/// would decide the environment before the header does. Whether the sandbox is
/// the token's own — and whether the token was granted the app's staging at
/// all — is the check made once the token is known: `environment_gate` for
/// `/fn`, the serve path's access check (`resolve::authorize`) for the page.
fn serve_tree_admits(
    (method, path): (&Method, &str),
    headers: &HeaderMap,
    hosts: &oxy_shared::hosts::HostsConfig,
) -> bool {
    if on_tenant_host(headers, hosts) || !names_an_agent_environment(headers) {
        return false;
    }
    let mut segments = path.trim_start_matches('/').splitn(3, '/');
    let (Some(org), Some(app)) = (segments.next(), segments.next()) else {
        return false;
    };
    if org.is_empty() || app.is_empty() || Uuid::parse_str(org).is_ok() {
        return false;
    }
    let rest = segments.next().unwrap_or("");
    match *method {
        Method::POST => is_function_call(rest) || rest == BEACON,
        Method::GET | Method::HEAD => !rest.starts_with("fn/"),
        _ => false,
    }
}

/// The page's telemetry batch, under the app: `POST` only.
const BEACON: &str = "__oxy/beacon";

/// `fn/<name>`: exactly one non-empty segment after `fn/`.
fn is_function_call(rest: &str) -> bool {
    rest.strip_prefix("fn/")
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

/// Whether the request arrived on an app subdomain or an org subdomain.
fn on_tenant_host(headers: &HeaderMap, hosts: &oxy_shared::hosts::HostsConfig) -> bool {
    let Some(host) = headers
        .get(http::header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    oxy_shared::hosts::app_host::parse_app_host(host).is_some()
        || oxy_shared::hosts::org_host::parse_org_subdomain(host, hosts).is_some()
}

/// Whether `X-Oxy-App-Env` is present and names an environment a sandbox
/// agent token can hold: a `dev-*` sandbox, or `staging`. Never production —
/// named, or meant by naming nothing.
fn names_an_agent_environment(headers: &HeaderMap) -> bool {
    headers
        .get(oxy_shared::hosts::env_request::ENV_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|name| AppEnvironment::parse(name.trim()))
        .is_some_and(|environment| match environment {
            AppEnvironment::Dev { .. } | AppEnvironment::Staging => true,
            AppEnvironment::Production => false,
        })
}

#[cfg(test)]
#[path = "sandbox_reach_tests.rs"]
mod tests;
