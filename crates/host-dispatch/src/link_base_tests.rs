//! `link_base`'s cases, moved with it from `oxy_surface_core::session::ops`
//! (`base_url_tests`) in domain S2-c.

use super::extract_base_url_raw;
use axum::http::HeaderMap;

/// The authenticated link base with no secure-cookie posture: what the old
/// lazy `is_request_secure` answered in a test, which sets no
/// `OXY_SESSION_COOKIE_*` variable. A case with `X-Forwarded-Proto` never
/// consults it.
fn link(h: &HeaderMap) -> String {
    super::extract_link_base_for_authenticated_request(h, false)
}

fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.insert(*k, v.parse().unwrap());
    }
    h
}

#[test]
fn a_cli_request_links_to_the_host_it_addressed() {
    let h = headers(&[
        ("host", "aip.staging.oxy.tech"),
        ("x-forwarded-proto", "https"),
    ]);
    assert_eq!(link(&h), "https://aip.staging.oxy.tech");
}

#[test]
fn a_proxy_that_rewrote_host_is_believed_about_the_original() {
    // Vite's dev proxy: `changeOrigin` sets Host to the backend, `xfwd`
    // says what the caller addressed.
    let h = headers(&[
        ("host", "localhost:3100"),
        ("x-forwarded-host", "127.0.0.1:5273"),
        ("x-forwarded-proto", "http"),
    ]);
    assert_eq!(link(&h), "http://127.0.0.1:5273");
}

#[test]
fn a_forwarded_host_that_is_not_loopback_never_reaches_an_invitation_link() {
    // An Owner's `oxyc api -X POST …/invitations -H 'X-Forwarded-Host: …'`:
    // the load balancer passes the header through, and the link is mailed
    // to the invitee.
    let h = headers(&[
        ("host", "aip.staging.oxy.tech"),
        ("x-forwarded-host", "oxygen-login.evil.example"),
        ("x-forwarded-proto", "https"),
    ]);
    assert_eq!(link(&h), "https://aip.staging.oxy.tech");
}

#[test]
fn a_forwarded_host_that_only_looks_loopback_is_ignored() {
    // Each passes a naive prefix or suffix check, and a browser reads each
    // as another host (or a broken URL).
    for forged in [
        "evil.example?.localhost",
        "evil.example#.localhost",
        "localhost:@evil.example",
        "localhost@evil.example",
        "127.0.0.1:5273/evil.example",
        "localhost:evil.example",
        "localhost:",
        "::1",
    ] {
        let h = headers(&[
            ("host", "aip.staging.oxy.tech"),
            ("x-forwarded-host", forged),
            ("x-forwarded-proto", "https"),
        ]);
        assert_eq!(link(&h), "https://aip.staging.oxy.tech", "{forged}");
    }
}

#[test]
fn a_bare_loopback_forwarded_host_is_believed() {
    for local in [
        "127.0.0.1:5273",
        "localhost:5173",
        "localhost",
        "[::1]:3000",
    ] {
        let h = headers(&[
            ("host", "localhost:3100"),
            ("x-forwarded-host", local),
            ("x-forwarded-proto", "http"),
        ]);
        assert_eq!(link(&h), format!("http://{local}"), "{local}");
    }
}

#[test]
fn a_local_host_without_a_proxy_stays_http() {
    let h = headers(&[("host", "localhost:3000")]);
    assert_eq!(link(&h), "http://localhost:3000");
}

#[test]
fn origin_still_wins_over_host() {
    let h = headers(&[
        ("origin", "https://app.oxygen-hq.com"),
        ("host", "internal:3000"),
    ]);
    assert_eq!(extract_base_url_raw(&h), "https://app.oxygen-hq.com");
}

#[test]
fn the_anonymous_helper_never_trusts_host() {
    // The magic-link path: a forged Host must not reach the emailed link.
    let h = headers(&[("host", "evil.example"), ("x-forwarded-proto", "https")]);
    assert_eq!(extract_base_url_raw(&h), "http://localhost:3000");
}

#[test]
fn no_headers_at_all_keeps_the_dev_default() {
    assert_eq!(
        extract_base_url_raw(&HeaderMap::new()),
        "http://localhost:3000"
    );
}
