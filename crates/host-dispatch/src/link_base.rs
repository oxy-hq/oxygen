//! The base URL a link Oxygen sends starts with, read off the request: what
//! the `Origin`/`Referer` names, else (for an authenticated caller) its `Host`
//! and the proxy's scheme, pinned off an org subdomain to the app host.
//!
//! Out of `oxy_surface_core::session` in domain S2-c (2026-12-03), unchanged but
//! for `secure` (below): the pin reads this crate's hosts
//! ([`crate::org_host_dispatch::parse_org_subdomain`],
//! [`crate::custom_apps_host_dispatch::admin_base_url`]), so these helpers left
//! app-core with the hosts, and app-core stopped depending on this crate.
//! `link_base_oracle_tests.rs` holds the pre-move bodies as the oracle.

use axum::http::HeaderMap;
use url::Url;

/// The origin the request's `Origin` (else `Referer`) names, pinned off an org
/// subdomain. It believes the request, so it is never the base of a link an
/// anonymous request makes Oxygen mail: that is
/// `anonymous_link::link_base_for_anonymous_request`.
pub fn extract_base_url_from_headers(headers: &HeaderMap) -> String {
    pin_org_subdomain_to_app_host(extract_base_url_raw(headers))
}

/// The fallback base when nothing better is known: a laptop's `oxy serve` on
/// its default port.
pub const LOCAL_DEFAULT_BASE: &str = "http://localhost:3000";

fn extract_base_url_raw(headers: &HeaderMap) -> String {
    origin_named_by_request(headers).unwrap_or_else(|| LOCAL_DEFAULT_BASE.to_string())
}

/// `scheme://host[:port]` as the request's `Origin` header states it, else as
/// its `Referer` does; `None` when it carries neither. What the request says,
/// unchecked: any client that is not a browser can send either header.
pub fn origin_named_by_request(headers: &HeaderMap) -> Option<String> {
    if let Some(origin) = headers.get("origin").and_then(|h| h.to_str().ok()) {
        let origin = origin.trim_end_matches('/');
        if origin.starts_with("http://") || origin.starts_with("https://") {
            return Some(origin.to_string());
        }
        // Some reverse proxies/CDNs may forward Origin without scheme.
        // Default to https for non-localhost hosts.
        let scheme = if origin.starts_with("localhost") || origin.starts_with("127.0.0.1") {
            "http"
        } else {
            "https"
        };
        return Some(format!("{scheme}://{origin}"));
    }

    if let Some(referer) = headers.get("referer").and_then(|h| h.to_str().ok())
        && let Ok(url) = Url::parse(referer)
        && let Some(host) = url.host_str()
    {
        let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
        return Some(format!("{}://{}{}", url.scheme(), host, port));
    }

    None
}

/// The origin for a link an AUTHENTICATED caller causes to be sent — an
/// invitation, an org's Owner invite. As [`extract_base_url_from_headers`],
/// plus one step before its localhost default: a request with no `Origin` and
/// no `Referer` (`oxyc`, a script) gets `Host` and the proxy's scheme, as the
/// frontline enrol link has always composed it. An invitation `oxyc` created
/// on staging used to email `http://localhost:3000/invite/…`.
///
/// Authenticated callers only, deliberately. `Host` is attacker-supplied on an
/// anonymous request, so the magic-link path must not use this: a forged
/// `Host` would mail someone else's sign-in link to the forger's server. Here
/// the only person who can forge it is the one sending their own invitation.
///
/// `secure` is the session cookie's posture for this request
/// (`oxy_surface_core::session::is_request_secure`), consulted only when the proxy
/// names no scheme. It is a pure read of the headers and the environment, so
/// the caller evaluating it first answers exactly what the lazy read did.
///
/// A loopback `X-Forwarded-Host` wins over `Host`, and no other does. The Vite
/// dev proxy rewrites `Host` to its upstream (`changeOrigin`) and says in that
/// header where the caller really addressed; without it, a native app talking
/// to a local stack through Vite gets links on the backend's port, which its
/// cookie and bearer don't cover. Any other value is ignored: these links are
/// mailed to someone else (the invitee), and production's load balancer passes
/// a client's `X-Forwarded-Host` through untouched, so believing it would let
/// an Owner have Oxy mail a real invitation pointing at any host they named.
/// A loopback link reaches only the recipient's own machine.
pub fn extract_link_base_for_authenticated_request(headers: &HeaderMap, secure: bool) -> String {
    let browser_told_us = headers.contains_key("origin") || headers.contains_key("referer");
    let named = |name: &str| {
        headers
            .get(name)
            .and_then(|h| h.to_str().ok())
            .map(|h| h.split(',').next().unwrap_or(h).trim())
            .filter(|h| !h.is_empty())
    };
    let host = named("x-forwarded-host")
        .filter(|h| is_bare_loopback_authority(h))
        .or_else(|| named("host"));
    let (false, Some(host)) = (browser_told_us, host) else {
        return extract_base_url_from_headers(headers);
    };
    let scheme = match headers
        .get("x-forwarded-proto")
        .and_then(|h| h.to_str().ok())
    {
        Some(p) if p.eq_ignore_ascii_case("http") => "http",
        Some(_) => "https",
        None if secure => "https",
        None if host.starts_with("localhost") || host.starts_with("127.0.0.1") => "http",
        None => "https",
    };
    pin_org_subdomain_to_app_host(format!("{scheme}://{host}"))
}

/// A loopback `host[:port]` and nothing else. The value is pasted into a link
/// verbatim, so it must parse to the same host for a browser as for the
/// loopback check: `evil.com?.localhost` ends in `.localhost`, and
/// `localhost:@evil.com` starts with `localhost`, yet a browser takes both to
/// `evil.com`. Only hostname/IP characters, a bracketed IPv6 literal and a
/// numeric port are accepted.
fn is_bare_loopback_authority(value: &str) -> bool {
    let plain = value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'));
    // What follows the host: nothing, or `:` and a port. An IPv6 literal's
    // colons sit inside its brackets.
    let after_host = value.rfind(']').map_or(value, |close| &value[close + 1..]);
    let port_ok = match after_host.split_once(':') {
        None => true,
        Some((_, port)) => !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()),
    };
    let Ok(authority) = value.parse::<axum::http::uri::Authority>() else {
        return false;
    };
    plain && port_ok && oxy_shared::origin::is_loopback_host(authority.host())
}

/// Centralized auth: OAuth callbacks and magic-link emails must resolve to a
/// single host (the app host) so providers need exactly one registered
/// callback. With the centralized-auth bounce in place, an auth request
/// already arrives on the app host — but if one ever lands on a bare org
/// subdomain (`pokehouse.oxygen-hq.com`), pin the base URL back to the app
/// host rather than echoing the subdomain. Non-subdomain hosts (app host,
/// custom-branded, localhost) pass through unchanged.
pub fn pin_org_subdomain_to_app_host(base: String) -> String {
    let Ok(url) = Url::parse(&base) else {
        return base;
    };
    let Some(host) = url.host_str() else {
        return base;
    };
    if crate::org_host_dispatch::parse_org_subdomain(host).is_some()
        && let Some(app_host) = crate::custom_apps_host_dispatch::admin_base_url()
    {
        return app_host;
    }
    base
}

#[cfg(test)]
#[path = "link_base_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "link_base_oracle_tests.rs"]
mod oracle_tests;
