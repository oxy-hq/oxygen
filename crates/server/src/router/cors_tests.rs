//! The CORS layer (moved out of `router/mod.rs` to keep it under its recorded size).

use super::*;

fn make_headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut m = HeaderMap::new();
    for (k, v) in pairs {
        m.insert(
            axum::http::header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    m
}

#[test]
fn no_origin_no_referer_allows_non_browser_clients() {
    // Programmatic clients (CLIs, server-to-server) legitimately omit both.
    assert!(is_allowed_origin(&HeaderMap::new()));
}

#[test]
fn dev_origin_localhost_5173_is_allowed() {
    // Vite's web-app calling the backend on :3000, cross-origin.
    let headers = make_headers(&[
        ("origin", "http://localhost:5173"),
        ("host", "localhost:3000"),
    ]);
    assert!(is_allowed_origin(&headers));
}

#[test]
fn dev_origin_localhost_5174_is_allowed() {
    let headers = make_headers(&[
        ("origin", "http://localhost:5174"),
        ("host", "localhost:3000"),
    ]);
    assert!(is_allowed_origin(&headers));
}

#[test]
fn dev_origin_localhost_3005_is_allowed() {
    // Customer-app dev servers run on the :3000–:3005 range (e.g. the
    // Command Center on :3005) and must reach the main `/api` cross-origin.
    let headers = make_headers(&[
        ("origin", "http://localhost:3005"),
        ("host", "localhost:3000"),
    ]);
    assert!(is_allowed_origin(&headers));
}

/// THE regression this rule replaced a port allowlist to fix.
///
/// Typing the loopback IP instead of the name is not a different setup, but
/// only `localhost` was listed — and Vite proxies `/api` with
/// `changeOrigin: true`, so `Host` arrives as the proxy *target's*
/// (`localhost:3000`) and the same-origin check can't rescue it either.
/// Every custom-app query answered 403 "origin not allowed", with nothing
/// in the URL to suggest the spelling was the problem.
#[test]
fn loopback_ip_origin_behind_the_vite_proxy_is_allowed() {
    let headers = make_headers(&[
        ("origin", "http://127.0.0.1:5173"),
        ("host", "localhost:3000"),
    ]);
    assert!(is_allowed_origin(&headers));
}

#[test]
fn unbracketed_ipv6_loopback_is_still_loopback() {
    // Not what a spec-compliant proxy emits, but the bracketed form is
    // handled deliberately and dropping the other silently is a worse
    // failure than handling both.
    let headers = make_headers(&[("origin", "http://[::1]:5173"), ("host", "::1")]);
    assert!(is_allowed_origin(&headers));
}

#[test]
fn ipv6_loopback_origin_is_allowed() {
    // Bracketed, and the address is all colons — the port split has to find
    // the closing bracket rather than the first `:`.
    let headers = make_headers(&[("origin", "http://[::1]:5173"), ("host", "[::1]:3000")]);
    assert!(is_allowed_origin(&headers));
}

#[test]
fn localhost_subdomain_origin_is_allowed() {
    // Org subdomains are exercised locally as `<slug>.localhost`, which
    // RFC 6761 reserves to loopback.
    let headers = make_headers(&[
        ("origin", "http://acme.localhost:5173"),
        ("host", "localhost:3000"),
    ]);
    assert!(is_allowed_origin(&headers));
}

#[test]
fn any_local_port_is_allowed() {
    // `OXY_DEV_PORT` / `OXY_DEV_PROXY_TARGET` exist so several dev servers
    // can coexist; a hard-coded port list made using them a 403.
    let headers = make_headers(&[
        ("origin", "http://localhost:4321"),
        ("host", "127.0.0.1:9876"),
    ]);
    assert!(is_allowed_origin(&headers));
}

/// The pair is what makes the loopback allowance safe. A page served from
/// the viewer's own machine posting at the production host would ride their
/// session cookie, so the *server* end has to be loopback too.
#[test]
fn loopback_origin_against_a_public_host_is_rejected() {
    let headers = make_headers(&[
        ("origin", "http://localhost:1234"),
        ("host", "app.oxygen-hq.com"),
    ]);
    assert!(!is_allowed_origin(&headers));
}

/// …and the converse: a public origin does not become allowed just because
/// the request happens to have arrived on loopback (behind a proxy that
/// dropped the forwarded host).
#[test]
fn public_origin_against_a_loopback_host_is_rejected() {
    let headers = make_headers(&[
        ("origin", "https://evil.example.com"),
        ("host", "localhost:3000"),
    ]);
    assert!(!is_allowed_origin(&headers));
}

/// `notlocalhost` and `localhost.evil.com` both contain the magic word.
/// Only a real label boundary counts.
#[test]
fn lookalike_hosts_are_not_loopback() {
    for origin in [
        "http://notlocalhost:5173",
        "http://localhost.evil.com",
        "http://127.0.0.1.evil.com",
    ] {
        let headers = make_headers(&[("origin", origin), ("host", "localhost:3000")]);
        assert!(
            !is_allowed_origin(&headers),
            "{origin} must not be loopback"
        );
    }
}

#[test]
fn self_origin_via_host_is_allowed() {
    // Standard same-domain deployment.
    let headers = make_headers(&[
        ("origin", "https://app-dev.oxygen-hq.com"),
        ("host", "app-dev.oxygen-hq.com"),
    ]);
    assert!(is_allowed_origin(&headers));
}

#[test]
fn self_origin_via_x_forwarded_host_is_allowed() {
    // Behind a TLS-terminating reverse proxy, `Host` is the internal
    // address; the public hostname comes in on `X-Forwarded-Host`.
    let headers = make_headers(&[
        ("origin", "https://app.oxygen-hq.com"),
        ("host", "oxy-internal.svc.cluster.local"),
        ("x-forwarded-host", "app.oxygen-hq.com"),
    ]);
    assert!(is_allowed_origin(&headers));
}

#[test]
fn referer_scheme_host_used_when_origin_absent() {
    let headers = make_headers(&[
        ("referer", "https://app.oxygen-hq.com/some/path?q=1"),
        ("host", "app.oxygen-hq.com"),
    ]);
    assert!(is_allowed_origin(&headers));
}

#[test]
fn cross_origin_outside_dev_or_self_is_rejected() {
    // An origin that isn't a canonical dev host and doesn't match the
    // server's own host is rejected — defence-in-depth carries over from
    // the old env-driven allowlist.
    let headers = make_headers(&[
        ("origin", "https://attacker.com"),
        ("host", "app.oxygen-hq.com"),
    ]);
    assert!(!is_allowed_origin(&headers));
}

/// The airway 503's reason rides a response header. A header a browser
/// cannot read cross-origin is a header that does not exist for the one
/// client that would branch on it, so the real layer must list it — not a
/// copy of the list, the layer.
#[tokio::test]
async fn airway_error_code_header_is_readable_cross_origin() {
    use agentic_http::routes::airway_not_servable::HEADER_ERROR_CODE;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::get;
    use tower::ServiceExt;

    let router = Router::new()
        .route("/", get(|| async { "" }))
        .layer(build_cors_layer());
    // The dev pair — the cross-origin caller this layer already admits.
    let req = Request::builder()
        .uri("/")
        .header("origin", "http://localhost:5173")
        .header("host", "localhost:3000")
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.expect("oneshot");

    let exposed = resp
        .headers()
        .get(header::ACCESS_CONTROL_EXPOSE_HEADERS)
        .expect("the layer exposes response headers")
        .to_str()
        .unwrap()
        .to_owned();
    assert!(
        exposed
            .split(',')
            .map(str::trim)
            .any(|h| h == HEADER_ERROR_CODE),
        "`{HEADER_ERROR_CODE}` is missing from Access-Control-Expose-Headers: {exposed}"
    );
}

fn lists(header_value: &str, name: &str) -> bool {
    header_value.split(',').map(str::trim).any(|h| h == name)
}

/// The read plane's request headers pass a cross-origin preflight: the real
/// layer, with the names the server itself reads (`read_plane::wire`), so the
/// two cannot drift.
#[tokio::test]
async fn read_plane_request_headers_pass_a_cross_origin_preflight() {
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::post;
    use oxy_api_custom_apps::custom_apps_functions::read_plane::wire as fn_wire;
    use tower::ServiceExt;

    let router = Router::new()
        .route("/", post(|| async { "" }))
        .layer(build_cors_layer());
    let preflight = Request::builder()
        .method("OPTIONS")
        .uri("/")
        .header("origin", "http://localhost:3005")
        .header("host", "localhost:3000")
        .header("access-control-request-method", "POST")
        .header(
            "access-control-request-headers",
            format!("{},if-none-match", fn_wire::MODE_HEADER),
        )
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(preflight).await.expect("oneshot");
    let allowed = resp
        .headers()
        .get(header::ACCESS_CONTROL_ALLOW_HEADERS)
        .expect("the preflight lists the allowed request headers")
        .to_str()
        .unwrap();
    for name in [fn_wire::MODE_HEADER, "if-none-match"] {
        assert!(lists(allowed, name), "`{name}` is not allowed: {allowed}");
    }
}

/// ... and the read plane's response headers are readable cross-origin.
#[tokio::test]
async fn read_plane_response_headers_are_readable_cross_origin() {
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::post;
    use oxy_api_custom_apps::custom_apps_functions::read_plane::wire as fn_wire;
    use tower::ServiceExt;

    let router = Router::new()
        .route("/", post(|| async { "" }))
        .layer(build_cors_layer());
    let req = Request::builder()
        .method("POST")
        .uri("/")
        .header("origin", "http://localhost:3005")
        .header("host", "localhost:3000")
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.expect("oneshot");
    let exposed = resp
        .headers()
        .get(header::ACCESS_CONTROL_EXPOSE_HEADERS)
        .expect("the layer exposes response headers")
        .to_str()
        .unwrap();
    let names = [
        "etag",
        fn_wire::DEPS_HEADER,
        fn_wire::MAX_AGE_HEADER,
        fn_wire::INVALIDATED_HEADER,
        fn_wire::CACHE_HEADER,
    ];
    for name in names {
        assert!(lists(exposed, name), "`{name}` is not exposed: {exposed}");
    }
}
