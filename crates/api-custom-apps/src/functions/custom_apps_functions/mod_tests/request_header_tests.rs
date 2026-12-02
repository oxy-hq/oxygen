use super::sanitize_request_headers;
use axum::http::HeaderMap;

fn hm(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.insert(
            axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            v.parse().unwrap(),
        );
    }
    h
}

// The one that matters. `oxy_session` and the bearer header carry the same
// JWT, so either one reaching app code is an escalation from "app author"
// to "any viewer of the app".
#[test]
fn credentials_never_reach_the_function() {
    let out = sanitize_request_headers(&hm(&[
        ("cookie", "oxy_session=eyJhbGciOi.REAL_JWT"),
        ("authorization", "Bearer eyJhbGciOi.REAL_JWT"),
        ("proxy-authorization", "Basic abc"),
        ("x-api-key", "sk-live-123"),
        ("x-oxy-required-role", "admin"),
        ("content-type", "application/json"),
    ]));
    assert_eq!(out.keys().collect::<Vec<_>>(), vec!["content-type"]);
    // Belt and braces: no value anywhere in the output carries the token.
    assert!(
        !out.values().any(|v| v.contains("REAL_JWT")),
        "a credential leaked into the isolate: {out:?}"
    );
}

#[test]
fn webhook_signatures_pass_without_needing_a_pr_per_provider() {
    let out = sanitize_request_headers(&hm(&[
        ("stripe-signature", "t=1,v1=abc"),
        ("x-hub-signature-256", "sha256=abc"),
        ("x-slack-request-timestamp", "1700000000"),
        ("x-shopify-hmac-sha256", "abc="),
    ]));
    assert_eq!(out.len(), 4, "{out:?}");
}

#[test]
fn a_repeated_header_keeps_its_first_value() {
    // `HeaderMap::get` — which the authenticator uses — returns the first
    // value, so app code must see the same one. Platform and app disagreeing
    // about which value is real for one request is the smuggling shape.
    let mut h = HeaderMap::new();
    h.append("x-forwarded-for", "1.1.1.1".parse().unwrap());
    h.append("x-forwarded-for", "2.2.2.2".parse().unwrap());
    let out = sanitize_request_headers(&h);
    assert_eq!(
        out.get("x-forwarded-for").map(String::as_str),
        Some("1.1.1.1")
    );
    assert_eq!(
        h.get("x-forwarded-for").unwrap().to_str().unwrap(),
        out["x-forwarded-for"],
        "must agree with what HeaderMap::get sees"
    );
}

#[test]
fn unknown_non_x_headers_are_dropped_and_names_are_lowercased() {
    let out = sanitize_request_headers(&hm(&[
        ("Content-Type", "text/csv"),
        ("referer", "https://example.com"),
        ("forwarded", "for=1.2.3.4"),
    ]));
    // Conservative default: only the allowlisted one survives, lowercased.
    assert_eq!(
        out.get("content-type").map(String::as_str),
        Some("text/csv")
    );
    assert!(!out.contains_key("referer"), "{out:?}");
    assert!(!out.contains_key("forwarded"), "{out:?}");
}
