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

pub use oxy_shared::hosts::app_host::{
    MAX_HOST_LABEL_LEN, ParsedAppHost, environment_host_label, parse_app_host, parse_subdomain,
};

/// [`oxy_shared::hosts::app_host::environment_url_for`] in this process's
/// hosts ([`crate::hosts::current`]).
pub fn environment_url_for(
    environment: &AppEnvironment,
    org_slug: &str,
    app_slug: &str,
) -> Option<String> {
    oxy_shared::hosts::app_host::environment_url_for(
        environment,
        org_slug,
        app_slug,
        &crate::hosts::current(),
    )
}

/// [`oxy_shared::hosts::app_host::subdomain_url_for`] in this process's hosts
/// ([`crate::hosts::current`]).
pub fn subdomain_url_for(org_slug: &str, app_slug: &str) -> Option<String> {
    oxy_shared::hosts::app_host::subdomain_url_for(org_slug, app_slug, &crate::hosts::current())
}

/// Absolute base URL of the admin host this cluster serves, e.g.
/// `https://app-staging.oxygen-hq.com`. Derived from `OXY_API_URL`
/// (same source as `HostsConfig::custom_apps_zone`). Returns `None` when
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
