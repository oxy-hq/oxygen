//! Host-based dispatch for v0 / Vercel custom-app bundle subdomains.
//!
//! Lets a v0-source app be reachable at
//! `https://<org>--<slug>.customer-apps[-<env>].<zone>/...` in addition
//! to the existing path-prefix URL
//! `https://<admin-host>/customer-apps/<org>/<slug>/...`.
//!
//! ## Why
//!
//! On path-prefix mode every Vercel app must set `basePath` /
//! `assetPrefix` in `next.config.js` so root-relative asset URLs
//! (`/_next/...`) and runtime `fetch("/api/...")` resolve under the
//! prefix. On a dedicated subdomain root is root for the upstream —
//! v0.dev-generated apps work out of the box with zero per-app config,
//! and runtime JS calls that construct URLs at execution time (which a
//! path-rewriting reverse proxy can't reach) also resolve correctly.
//!
//! ## Design choices
//!
//! - **Pure structural match for dispatch.** The middleware does not
//!   read any env var. It treats any Host of shape
//!   `<org>--<slug>.customer-apps[-<env>]?.<zone>` as a custom-app
//!   subdomain. This means the same image works in dev, staging, prod,
//!   and any custom domain the cluster operator points at it — no
//!   per-env config drift. The `customer-apps` second label is the
//!   discriminator (an admin host like `app-dev.oxygen-hq.com` has no
//!   `--` in the first label and no `customer-apps` second label, so
//!   it never matches).
//!
//! - **URL generation auto-derives from `OXY_API_URL`.** The admin UI
//!   needs an absolute subdomain URL to render alongside the subpath
//!   URL. We derive it by looking at the cluster's admin host
//!   (extracted from `OXY_API_URL`, which every cloud deployment
//!   already sets) and applying the `app{-env}` ↔ `customer-apps{-env}`
//!   convention. No new env var. Returns `None` when the admin host
//!   doesn't fit the convention (e.g. local `http://localhost:3000` or
//!   a custom-branded host), in which case the admin UI just hides the
//!   subdomain URL row.
//!
//! ## How
//!
//! A tower middleware sits in front of the router. On every request:
//!
//!   1. Check the `Host` header. If structural parse yields
//!      `(org, slug)`, the URI path is rewritten from `/<rest>` to
//!      `/customer-apps/<org>/<slug>/<rest>` so the existing
//!      `/customer-apps/{*path}` route handler (`serve_dispatch`)
//!      takes over with no other changes.
//!   2. Otherwise the request passes through unchanged.
//!
//! Critical exception: requests with path `/api/...` are left
//! untouched even on a subdomain host. Bundle SDK calls like
//! `fetch("/api/projects/.../query")` from a bundle hosted at
//! `mars--app.customer-apps-dev.oxygen-hq.com` must land on the data
//! API (this same oxy backend), NOT be proxied to the upstream Vercel.
//! Keeping the URI unchanged lets the normal `/api/*` router handle
//! them with the existing cookie- or API-key-based auth.

use axum::extract::{Request, State};
use axum::http::Uri;
use axum::middleware::Next;
use axum::response::Response;

use oxy_shared::custom_app_environment::AppEnvironment;

use crate::HostDispatch;

/// A custom-app host, split into the environment it addresses and the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedAppHost {
    pub environment: AppEnvironment,
    pub org_slug: String,
    pub app_slug: String,
}

/// Parse `[<env>--]<org>--<slug>.customer-apps[-<cluster>]?.<rest>` from a `Host`
/// header value.
///
/// Rules:
/// - Strips any `:port` tail (so dev-server hosts work).
/// - The second label must be exactly `customer-apps` or start with
///   `customer-apps-` (`customer-apps-dev`, `customer-apps-staging`, …). That
///   suffix names the oxy *cluster*, not the app environment.
/// - The first label splits on `--` into exactly two segments (production) or
///   three (environment first). App slugs cannot contain `--`
///   (`oxy_custom_apps::app_names::is_valid_slug`) and org slugs cannot either
///   (`organizations/ops.rs::is_reserved_slug`), so the split is unambiguous.
/// - A three-segment host must name a non-production environment: production is
///   only ever the bare form, so every environment has exactly one host.
/// - Org and slug are non-empty. Neither can contain `.`, because the first label
///   ends at the first `.` (defence against a crafted host riding the wildcard).
pub fn parse_app_host(host: &str) -> Option<ParsedAppHost> {
    let host_no_port = host.split(':').next().unwrap_or(host);
    let (prefix, rest) = host_no_port.split_once('.')?;
    let second_label = rest.split('.').next()?;
    if second_label != "customer-apps" && !second_label.starts_with("customer-apps-") {
        return None;
    }
    // Pull at most four segments off the iterator instead of collecting into a Vec:
    // this runs on every custom-app request. The fourth `next()` only tells three
    // segments apart from four or more.
    let mut segments = prefix.split("--");
    let (environment, org, slug) = match (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) {
        (Some(org), Some(slug), None, _) => (AppEnvironment::Production, org, slug),
        (Some(env), Some(org), Some(slug), None) => {
            let environment = AppEnvironment::parse(env)?;
            if environment == AppEnvironment::Production {
                return None;
            }
            (environment, org, slug)
        }
        _ => return None,
    };
    if org.is_empty() || slug.is_empty() {
        return None;
    }
    Some(ParsedAppHost {
        environment,
        org_slug: org.to_string(),
        app_slug: slug.to_string(),
    })
}

/// `(org_slug, app_slug)` for a custom-app host **of any environment**; `None`
/// for every other host. The rewrite, the login bounce and the serve plane's
/// "on a subdomain?" all need the app, and the environment is read separately
/// ([`crate::custom_app_env_request::request_environment`]) where it matters.
pub fn parse_subdomain(host: &str) -> Option<(String, String)> {
    let parsed = parse_app_host(host)?;
    Some((parsed.org_slug, parsed.app_slug))
}

/// A DNS label is at most 63 bytes. An environment whose `<env>--<org>--<slug>`
/// label would be longer has no host (spec §3.2).
pub const MAX_HOST_LABEL_LEN: usize = 63;

/// The first host label of `environment` of app `org_slug/app_slug`, or `None`
/// when it would not fit in a DNS label.
pub fn environment_host_label(
    environment: &AppEnvironment,
    org_slug: &str,
    app_slug: &str,
) -> Option<String> {
    let label = match environment {
        AppEnvironment::Production => format!("{org_slug}--{app_slug}"),
        other => format!("{other}--{org_slug}--{app_slug}"),
    };
    (label.len() <= MAX_HOST_LABEL_LEN).then_some(label)
}

/// The absolute URL of an app environment's host, e.g.
/// `https://staging--acme--store.customer-apps.oxygen-hq.com/`. `None` when the
/// zone cannot be derived (see [`subdomain_url_for`]) or the label would exceed
/// [`MAX_HOST_LABEL_LEN`] — that environment is then reachable only by the path
/// URL with an explicit credential.
pub fn environment_url_for(
    environment: &AppEnvironment,
    org_slug: &str,
    app_slug: &str,
) -> Option<String> {
    let label = environment_host_label(environment, org_slug, app_slug)?;
    let zone = custom_apps_zone()?;
    Some(format!("https://{label}.{zone}/"))
}

/// Build the absolute subdomain URL for an app, e.g.
/// `https://mars--command-center.customer-apps-dev.oxygen-hq.com/`.
///
/// Auto-derives the customer-apps zone from `OXY_API_URL` by stripping
/// the leading `app` (`app-dev`/`app-staging`/`app` → `customer-apps-dev`
/// /`customer-apps-staging`/`customer-apps`). Returns `None` when:
/// - no zone is configured or derivable — see [`custom_apps_zone`] for the
///   order (`OXY_CUSTOM_APPS_ZONE`, an `app…` admin host, then
///   `customer-apps.` under `OXY_ORG_SUBDOMAIN_ZONE`), e.g. `localhost`.
///
/// In any of those cases the admin UI hides the "Subdomain URL" row;
/// the path-prefix URL still works for both v0 and S3 sources.
pub fn subdomain_url_for(org_slug: &str, app_slug: &str) -> Option<String> {
    let zone = custom_apps_zone()?;
    Some(format!("https://{org_slug}--{app_slug}.{zone}/"))
}

/// Compute the customer-apps zone for this deployment by mapping the
/// admin host's `app{-env}` first label to `customer-apps{-env}`.
///
/// `OXY_API_URL = https://app-dev.oxygen-hq.com/api`
///   → admin host `app-dev.oxygen-hq.com`
///   → first label `app-dev`, suffix `-dev`
///   → zone `customer-apps-dev.oxygen-hq.com`
///
/// `OXY_API_URL = https://app.oxygen-hq.com/api`
///   → first label `app`, suffix ``
///   → zone `customer-apps.oxygen-hq.com`
///
/// In order:
/// - `OXY_CUSTOM_APPS_ZONE` (leading dot tolerated) wins, the same shape as
///   `OXY_ORG_SUBDOMAIN_ZONE`.
/// - An admin host whose first label starts with `app` maps as above.
/// - Otherwise `customer-apps.` under the org-subdomain zone
///   ([`org_subdomain_zone`](crate::org_host_dispatch::org_subdomain_zone)):
///   dev's `aip.dev.oxy.tech` sets `OXY_ORG_SUBDOMAIN_ZONE=dev.oxy.tech`, so
///   its apps live under `customer-apps.dev.oxy.tech`, the wildcard its DNS
///   already serves. Without that fallback dev and staging had no zone, and
///   the console's staging preview was unavailable there.
///
/// A custom-branded host with neither variable set gets `None`; subdomain
/// URLs are simply not surfaced.
pub(crate) fn custom_apps_zone() -> Option<String> {
    crate::hosts::current().custom_apps_zone()
}

/// Absolute base URL of the admin host this cluster serves, e.g.
/// `https://app-staging.oxygen-hq.com`. Derived from `OXY_API_URL`
/// (same source as [`custom_apps_zone`]). Returns `None` when
/// `OXY_API_URL` is unset / malformed.
///
/// Used by the customer-apps serve path to bounce unauthenticated
/// visitors hitting a subdomain URL to the admin host's `/login`
/// page. The subdomain doesn't serve the login SPA, so echoing the
/// request Host back into the redirect produces an infinite loop:
/// 302 → dispatcher rewrites `/login` to
/// `/customer-apps/<org>/<slug>/login` → another 302 with a longer
/// `?return_to=` appended → … until nginx returns 414 Request-URI
/// Too Large.
pub fn admin_base_url() -> Option<String> {
    crate::hosts::current().admin_base_url()
}

/// Tower middleware that rewrites subdomain requests to the path-prefix
/// form so the existing `/customer-apps/{*path}` route handles them.
///
/// Applied to the outer router so every request is inspected. Cheap:
/// one Host-header read + at most three delimiter scans (`:`, then `.`
/// twice), with no allocation, on the non-matching fast path.
///
/// Its state is the [`HostDispatch`] `oxy-server` builds: a verified custom
/// domain is looked up on its platform database.
pub async fn subdomain_rewrite_middleware(
    State(dispatch): State<HostDispatch>,
    request: Request,
    next: Next,
) -> Response {
    let Some(host) = request
        .headers()
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
    else {
        return next.run(request).await;
    };
    let Some((org, slug)) = parse_subdomain(host) else {
        return custom_domain_dispatch(&dispatch, request, next).await;
    };
    rewrite_to_app(request, next, &org, &slug).await
}

/// A request on a customer-owned hostname: when it is a verified custom domain
/// (`crate::custom_domain_host`), attach the [`CustomDomainCtx`] and serve it as
/// the app's subdomain would be served. Any other host passes through untouched
/// — the product host takes the zone check in [`candidate_host`] and never
/// reaches the lookup.
///
/// [`CustomDomainCtx`]: crate::custom_domain_host::CustomDomainCtx
/// [`candidate_host`]: crate::custom_domain_host::candidate_host
async fn custom_domain_dispatch(
    dispatch: &HostDispatch,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(candidate) = request
        .headers()
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(crate::custom_domain_host::candidate_host)
    else {
        return next.run(request).await;
    };
    let Some(ctx) = crate::custom_domain_host::resolve(&*dispatch.db, &candidate).await else {
        return next.run(request).await;
    };
    let (org, slug) = (ctx.org_slug.clone(), ctx.app_slug.clone());
    request.extensions_mut().insert(ctx);
    rewrite_to_app(request, next, &org, &slug).await
}

/// Rewrite a request on an app's own host (platform subdomain or custom domain)
/// to the path-prefix form, leaving `/api/*` and an already-prefixed path alone.
async fn rewrite_to_app(request: Request, next: Next, org: &str, slug: &str) -> Response {
    // Bundle SDK calls land on the data API, NOT on the upstream
    // Vercel. Keep `/api/*` requests untouched even on a subdomain
    // host so the normal `/api/*` router handles them.
    let original_path = request.uri().path();
    if original_path == "/api" || original_path.starts_with("/api/") {
        return next.run(request).await;
    }

    // If the request already carries the path-prefix form
    // `/customer-apps/<org>/<slug>/...` for THIS subdomain's
    // (org, slug) pair, pass it through unchanged — see
    // [`already_canonicalized`] for the rationale.
    if already_canonicalized(original_path, org, slug) {
        return next.run(request).await;
    }

    let new_path = format!("/customer-apps/{org}/{slug}{original_path}");
    let Some(new_uri) = rewrite_uri_path(request.uri(), &new_path) else {
        return next.run(request).await;
    };

    let (mut parts, body) = request.into_parts();
    parts.uri = new_uri;
    let new_request = Request::from_parts(parts, body);
    next.run(new_request).await
}

/// True when `path` already matches the path-prefix form
/// `/customer-apps/<org>/<slug>(/...)` for THIS subdomain's
/// (org, slug) pair — in which case the middleware must NOT rewrite,
/// because doing so would produce
/// `/customer-apps/<org>/<slug>/customer-apps/<org>/<slug>/...` and
/// 404 every asset.
///
/// This is the common case for S3-source apps (`oxyc publish`): the
/// bundle was built with `OXY_APP_BASE_PATH=/customer-apps/<org>/<slug>/`
/// baked into every asset URL, so the very first HTML response on the
/// subdomain contains `<script src="/customer-apps/<org>/<slug>/_next/...">`.
/// The browser then fetches those URLs on the subdomain host; without
/// this guard the middleware would double-prefix them, every asset
/// would 404, and the page would render blank.
///
/// (v0-source apps don't hit this because their upstream HTML is
/// root-rooted — `/_next/...` not `/customer-apps/.../_next/...` —
/// and the middleware correctly prefixes them once. S3 apps were
/// built before the subdomain existed and bake the subpath into the
/// bytes.)
fn already_canonicalized(path: &str, org: &str, slug: &str) -> bool {
    let target = format!("/customer-apps/{org}/{slug}");
    path == target || path.starts_with(&format!("{target}/"))
}

/// Replace only the path of `original`, preserving scheme, authority,
/// and query. Returns `None` if the resulting URI is invalid (which
/// shouldn't happen given the inputs but we fail open rather than
/// panic).
fn rewrite_uri_path(original: &Uri, new_path: &str) -> Option<Uri> {
    let path_and_query = match original.query() {
        Some(q) => format!("{new_path}?{q}"),
        None => new_path.to_string(),
    };
    let mut builder = Uri::builder().path_and_query(path_and_query);
    if let Some(scheme) = original.scheme() {
        builder = builder.scheme(scheme.clone());
    }
    if let Some(authority) = original.authority() {
        builder = builder.authority(authority.clone());
    }
    builder.build().ok()
}

#[cfg(test)]
#[path = "custom_apps_host_dispatch_tests.rs"]
mod tests;
