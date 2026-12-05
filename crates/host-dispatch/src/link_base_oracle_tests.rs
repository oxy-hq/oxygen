//! The oracle for the S2-c move: `oxy_surface_core::session::ops`'s URL helpers
//! and `is_request_secure` exactly as they were on main before the move (doc
//! comments dropped; `old_` prefixes; `crate::origin` spelled as the kernel
//! path it re-exported). The moved helpers must answer what these answered for
//! every request in the grid below, including default ports and host case.

use axum::http::HeaderMap;
use url::Url;

fn old_extract_base_url_from_headers(headers: &HeaderMap) -> String {
    old_pin_org_subdomain_to_app_host(old_extract_base_url_raw(headers))
}

const OLD_LOCAL_DEFAULT_BASE: &str = "http://localhost:3000";

fn old_extract_base_url_raw(headers: &HeaderMap) -> String {
    old_origin_named_by_request(headers).unwrap_or_else(|| OLD_LOCAL_DEFAULT_BASE.to_string())
}

fn old_origin_named_by_request(headers: &HeaderMap) -> Option<String> {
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

fn old_extract_link_base_for_authenticated_request(headers: &HeaderMap) -> String {
    let browser_told_us = headers.contains_key("origin") || headers.contains_key("referer");
    let named = |name: &str| {
        headers
            .get(name)
            .and_then(|h| h.to_str().ok())
            .map(|h| h.split(',').next().unwrap_or(h).trim())
            .filter(|h| !h.is_empty())
    };
    let host = named("x-forwarded-host")
        .filter(|h| old_is_bare_loopback_authority(h))
        .or_else(|| named("host"));
    let (false, Some(host)) = (browser_told_us, host) else {
        return old_extract_base_url_from_headers(headers);
    };
    let scheme = match headers
        .get("x-forwarded-proto")
        .and_then(|h| h.to_str().ok())
    {
        Some(p) if p.eq_ignore_ascii_case("http") => "http",
        Some(_) => "https",
        None if old_is_request_secure(headers) => "https",
        None if host.starts_with("localhost") || host.starts_with("127.0.0.1") => "http",
        None => "https",
    };
    old_pin_org_subdomain_to_app_host(format!("{scheme}://{host}"))
}

fn old_is_bare_loopback_authority(value: &str) -> bool {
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

fn old_pin_org_subdomain_to_app_host(base: String) -> String {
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

fn old_is_request_secure(headers: &HeaderMap) -> bool {
    if std::env::var("OXY_SESSION_COOKIE_FORCE_SECURE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        return true;
    }
    // Auto-enable Secure when a real domain scope is configured.
    if let Ok(domain) = std::env::var("OXY_SESSION_COOKIE_DOMAIN") {
        let domain = domain.trim().to_ascii_lowercase();
        if !domain.is_empty() && !domain.contains("localhost") && !domain.contains("127.0.0.1") {
            return true;
        }
    }
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.insert(*k, v.parse().unwrap());
    }
    h
}

/// Each header the helpers read, with the values it takes in the grid
/// (`None`: absent).
const AXES: [(&str, &[Option<&str>]); 5] = [
    (
        "origin",
        &[
            None,
            Some("https://app.oxygen-hq.com"),
            Some("https://App.Oxygen-HQ.com:443/"),
            Some("http://localhost:3000"),
            Some("localhost:5173"),
            Some("app.oxygen-hq.com"),
        ],
    ),
    (
        "referer",
        &[
            None,
            Some("https://App.Oxygen-HQ.com:443/settings?x=1"),
            Some("http://localhost:80/a"),
            Some("https://aip.staging.oxy.tech:8443/p"),
            Some("not a url"),
        ],
    ),
    (
        "host",
        &[
            None,
            Some("aip.staging.oxy.tech"),
            Some("Example.COM:443"),
            Some("localhost:3000"),
            Some("127.0.0.1"),
        ],
    ),
    (
        "x-forwarded-host",
        &[
            None,
            Some("127.0.0.1:5273"),
            Some("[::1]:3000"),
            Some("evil.example?.localhost"),
            Some("localhost, evil.example"),
        ],
    ),
    (
        "x-forwarded-proto",
        &[
            None,
            Some("http"),
            Some("https"),
            Some("HTTPS"),
            Some("ftp"),
        ],
    ),
];

/// Every combination of [`AXES`]: the product, one axis at a time.
fn grid() -> Vec<HeaderMap> {
    AXES.iter()
        .fold(vec![HeaderMap::new()], |sofar, (name, values)| {
            sofar
                .iter()
                .flat_map(|base| values.iter().map(move |v| with(base, *name, *v)))
                .collect()
        })
}

/// `base` plus `name: value`, or `base` unchanged when `value` is `None`.
fn with(base: &HeaderMap, name: &'static str, value: Option<&str>) -> HeaderMap {
    let mut h = base.clone();
    if let Some(v) = value {
        h.insert(name, v.parse().unwrap());
    }
    h
}

#[test]
fn the_moved_helpers_answer_what_the_old_ones_did() {
    let grid = grid();
    assert_eq!(grid.len(), 6 * 5 * 5 * 5 * 5);
    for h in &grid {
        assert_eq!(
            super::origin_named_by_request(h),
            old_origin_named_by_request(h),
            "{h:?}"
        );
        assert_eq!(
            super::extract_base_url_from_headers(h),
            old_extract_base_url_from_headers(h),
            "{h:?}"
        );
        assert_eq!(
            super::extract_link_base_for_authenticated_request(h, old_is_request_secure(h)),
            old_extract_link_base_for_authenticated_request(h),
            "{h:?}"
        );
    }
    assert_eq!(super::LOCAL_DEFAULT_BASE, OLD_LOCAL_DEFAULT_BASE);
}

#[test]
fn the_pin_answers_what_the_old_one_did() {
    for base in [
        "https://app.oxygen-hq.com",
        "https://Pokehouse.Oxygen-HQ.com:443",
        "http://localhost:3000",
        "not a url",
        "",
        "https://[::1]:8443",
    ] {
        assert_eq!(
            super::pin_org_subdomain_to_app_host(base.to_string()),
            old_pin_org_subdomain_to_app_host(base.to_string()),
            "{base}"
        );
    }
}

/// The URL outputs themselves, so a change to both copies still fails: the
/// `Referer` path drops a default port and lower-cases the host (it goes
/// through `url::Url`); the `Origin` and `Host` paths keep what was sent.
#[test]
fn default_ports_and_host_case_are_pinned() {
    let referer = headers(&[("referer", "https://App.Oxygen-HQ.com:443/settings?x=1")]);
    assert_eq!(
        super::origin_named_by_request(&referer).as_deref(),
        Some("https://app.oxygen-hq.com")
    );
    let non_default = headers(&[("referer", "https://aip.staging.oxy.tech:8443/p")]);
    assert_eq!(
        super::origin_named_by_request(&non_default).as_deref(),
        Some("https://aip.staging.oxy.tech:8443")
    );
    let http_default = headers(&[("referer", "http://localhost:80/a")]);
    assert_eq!(
        super::origin_named_by_request(&http_default).as_deref(),
        Some("http://localhost")
    );
    let origin = headers(&[("origin", "https://App.Oxygen-HQ.com:443/")]);
    assert_eq!(
        super::origin_named_by_request(&origin).as_deref(),
        Some("https://App.Oxygen-HQ.com:443")
    );
    let bare = headers(&[("origin", "app.oxygen-hq.com")]);
    assert_eq!(
        super::origin_named_by_request(&bare).as_deref(),
        Some("https://app.oxygen-hq.com")
    );
    let host = headers(&[("host", "Example.COM:443"), ("x-forwarded-proto", "https")]);
    assert_eq!(
        super::extract_link_base_for_authenticated_request(&host, false),
        "https://Example.COM:443"
    );
    // With no hosts configured in a test process the pin is inert: an
    // unparseable or non-subdomain base passes through unchanged.
    assert_eq!(
        super::pin_org_subdomain_to_app_host("not a url".to_string()),
        "not a url"
    );
}
