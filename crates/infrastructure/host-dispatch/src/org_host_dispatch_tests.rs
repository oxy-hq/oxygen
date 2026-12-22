//! `org_host_dispatch`'s tests, in their own file to keep the module under the size
//! limit (`bca.toml`).

use super::*;

fn env_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

// ── reserved labels ───────────────────────────────────────────────────

#[test]
fn reserved_covers_infra_and_admin_hosts() {
    for l in [
        "app",
        "aip",
        "www",
        "api",
        "app-dev",
        "app-staging",
        "customer-apps",
        "customer-apps-dev",
        "",
    ] {
        assert!(is_reserved_label(l), "{l} should be reserved");
    }
}

#[test]
fn reserved_allows_normal_org_labels() {
    for l in ["pokehouse", "acme", "mars", "my-org", "store123"] {
        assert!(!is_reserved_label(l), "{l} should NOT be reserved");
    }
}

#[test]
fn reserved_env_override_adds_labels() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_RESERVED_SUBDOMAINS", "pokehouse, special");
    }
    assert!(is_reserved_label("pokehouse"));
    assert!(is_reserved_label("special"));
    assert!(!is_reserved_label("acme"));
    unsafe {
        std::env::remove_var("OXY_RESERVED_SUBDOMAINS");
    }
}

#[test]
fn reserved_covers_the_mail_in_label_but_not_its_neighbours() {
    assert!(is_reserved_label("in"));
    assert!(!is_reserved_label("inn"));
    assert!(!is_reserved_label("in-n-out"));
}

// ── zone parse ────────────────────────────────────────────────────────

#[test]
fn parse_matches_bare_org_subdomain() {
    assert_eq!(
        parse_org_subdomain_in_zone("pokehouse.oxygen-hq.com", "oxygen-hq.com"),
        Some("pokehouse".to_string())
    );
}

#[test]
fn parse_strips_port_and_trailing_dot() {
    assert_eq!(
        parse_org_subdomain_in_zone("pokehouse.oxygen-hq.com:443", "oxygen-hq.com"),
        Some("pokehouse".to_string())
    );
    assert_eq!(
        parse_org_subdomain_in_zone("pokehouse.oxygen-hq.com.", "oxygen-hq.com"),
        Some("pokehouse".to_string())
    );
}

#[test]
fn parse_rejects_admin_and_reserved() {
    assert_eq!(
        parse_org_subdomain_in_zone("app.oxygen-hq.com", "oxygen-hq.com"),
        None
    );
    assert_eq!(
        parse_org_subdomain_in_zone("api.oxygen-hq.com", "oxygen-hq.com"),
        None
    );
}

#[test]
fn parse_rejects_bare_zone() {
    assert_eq!(
        parse_org_subdomain_in_zone("oxygen-hq.com", "oxygen-hq.com"),
        None
    );
}

#[test]
fn parse_rejects_multi_label_prefix() {
    // Wildcard-hijack defense: `evil.pokehouse.<zone>` must not match.
    assert_eq!(
        parse_org_subdomain_in_zone("evil.pokehouse.oxygen-hq.com", "oxygen-hq.com"),
        None
    );
}

#[test]
fn parse_rejects_custom_apps_host() {
    // The customer-apps host has a multi-label prefix → no match here
    // (it's handled by custom_apps_host_dispatch, which runs first).
    assert_eq!(
        parse_org_subdomain_in_zone("acme--store.customer-apps.oxygen-hq.com", "oxygen-hq.com"),
        None
    );
}

#[test]
fn parse_rejects_other_zone() {
    assert_eq!(
        parse_org_subdomain_in_zone("pokehouse.example.com", "oxygen-hq.com"),
        None
    );
}

// ── raw label parse (reserved included) ───────────────────────────────

#[test]
fn raw_label_keeps_reserved_and_org_labels() {
    // Unlike parse_org_subdomain_in_zone, the raw parse does NOT filter
    // reserved labels — the dispatch classifier needs to see `app`/`aip`.
    for (host, want) in [
        ("aip.oxygen-hq.com", Some("aip")),
        ("app.oxygen-hq.com", Some("app")),
        ("www.oxygen-hq.com", Some("www")),
        ("pokehouse.oxygen-hq.com", Some("pokehouse")),
    ] {
        assert_eq!(
            parse_host_label_in_zone(host, "oxygen-hq.com"),
            want.map(str::to_string),
            "host={host}"
        );
    }
}

#[test]
fn raw_label_rejects_bare_zone_and_multi_label() {
    assert_eq!(
        parse_host_label_in_zone("oxygen-hq.com", "oxygen-hq.com"),
        None
    );
    assert_eq!(
        parse_host_label_in_zone("evil.pokehouse.oxygen-hq.com", "oxygen-hq.com"),
        None
    );
    assert_eq!(
        parse_host_label_in_zone("pokehouse.example.com", "oxygen-hq.com"),
        None
    );
}

// ── product-host classification (the unknown-host redirect fix) ────────

#[test]
fn app_host_label_tracks_api_url() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "https://app.oxygen-hq.com/api");
    }
    assert_eq!(
        crate::hosts::current().app_host_label(),
        Some("app".to_string())
    );
    // Today: `app` serves through; `aip` is reserved-but-not-product, so it
    // falls into the redirect-to-app branch (the reported bug).
    assert!(is_app_host_label("app"));
    assert!(!is_app_host_label("aip"));
    assert!(is_reserved_label("aip") && !is_app_host_label("aip"));
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
}

#[test]
fn app_host_label_follows_rename() {
    // After the app→aip rename, OXY_API_URL points at the aip host: now
    // `aip` serves through and `app` is the one that redirects. No code
    // change needed — the classifier follows config.
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "https://aip.oxygen-hq.com/api");
    }
    assert_eq!(
        crate::hosts::current().app_host_label(),
        Some("aip".to_string())
    );
    assert!(is_app_host_label("aip"));
    assert!(!is_app_host_label("app"));
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
}

// ── zone derivation ───────────────────────────────────────────────────

#[test]
fn zone_from_prod_api_url() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::remove_var("OXY_ORG_SUBDOMAIN_ZONE");
        std::env::set_var("OXY_API_URL", "https://app.oxygen-hq.com/api");
    }
    assert_eq!(org_subdomain_zone(), Some("oxygen-hq.com".to_string()));
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
}

#[test]
fn zone_none_for_env_host_without_override() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::remove_var("OXY_ORG_SUBDOMAIN_ZONE");
        std::env::set_var("OXY_API_URL", "https://app-dev.oxygen-hq.com/api");
    }
    // app-dev must NOT silently derive the apex zone (cross-env collision).
    assert_eq!(org_subdomain_zone(), None);
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
}

#[test]
fn zone_override_wins() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_ORG_SUBDOMAIN_ZONE", ".dev.oxygen-hq.com");
        std::env::set_var("OXY_API_URL", "https://app-dev.oxygen-hq.com/api");
    }
    assert_eq!(org_subdomain_zone(), Some("dev.oxygen-hq.com".to_string()));
    unsafe {
        std::env::remove_var("OXY_ORG_SUBDOMAIN_ZONE");
        std::env::remove_var("OXY_API_URL");
    }
}

#[test]
fn zone_none_for_localhost() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::remove_var("OXY_ORG_SUBDOMAIN_ZONE");
        std::env::set_var("OXY_API_URL", "http://localhost:3000/api");
    }
    assert_eq!(org_subdomain_zone(), None);
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
}

// ── app-path rewrite ──────────────────────────────────────────────────

#[test]
fn rewrite_app_path_with_tail() {
    assert_eq!(
        rewrite_app_path("/a/store-pulse/assets/x.js", "pokehouse"),
        Some("/customer-apps/pokehouse/store-pulse/assets/x.js".to_string())
    );
}

#[test]
fn rewrite_app_path_root_with_slash() {
    assert_eq!(
        rewrite_app_path("/a/store-pulse/", "pokehouse"),
        Some("/customer-apps/pokehouse/store-pulse/".to_string())
    );
}

#[test]
fn rewrite_app_path_no_trailing() {
    assert_eq!(
        rewrite_app_path("/a/store-pulse", "pokehouse"),
        Some("/customer-apps/pokehouse/store-pulse".to_string())
    );
}

#[test]
fn rewrite_app_path_rejects_non_app_and_empty() {
    assert_eq!(rewrite_app_path("/threads/123", "pokehouse"), None);
    assert_eq!(rewrite_app_path("/a/", "pokehouse"), None);
    assert_eq!(rewrite_app_path("/", "pokehouse"), None);
}

// ── html navigation + cookie sniff ────────────────────────────────────

#[test]
fn html_navigation_detection() {
    let mut h = HeaderMap::new();
    h.insert(
        header::ACCEPT,
        "text/html,application/xhtml+xml".parse().unwrap(),
    );
    assert!(is_html_navigation(&axum::http::Method::GET, &h));
    assert!(!is_html_navigation(&axum::http::Method::POST, &h));

    let mut json = HeaderMap::new();
    json.insert(header::ACCEPT, "application/json".parse().unwrap());
    assert!(!is_html_navigation(&axum::http::Method::GET, &json));
}

#[test]
fn session_cookie_sniff() {
    let mut h = HeaderMap::new();
    h.insert(
        header::COOKIE,
        format!("foo=1; {SESSION_COOKIE_NAME}=abc.def; bar=2")
            .parse()
            .unwrap(),
    );
    assert!(has_session_cookie(&h));

    let mut none = HeaderMap::new();
    none.insert(header::COOKIE, "foo=1; bar=2".parse().unwrap());
    assert!(!has_session_cookie(&none));

    assert!(!has_session_cookie(&HeaderMap::new()));
}

// ── injection ─────────────────────────────────────────────────────────

#[test]
fn splice_injects_before_head_close() {
    let ctx = OrgSubdomainCtx {
        org_id: Uuid::nil(),
        org_slug: "pokehouse".to_string(),
        default_workspace_id: Some(Uuid::nil()),
    };
    let html = b"<html><head><title>x</title></head><body></body></html>";
    let out = splice_org_script(html, &ctx);
    let s = String::from_utf8(out).unwrap();
    assert!(s.contains("window.__OXY_ORG__=JSON.parse("));
    assert!(s.contains("\"orgSlug\":\"pokehouse\""));
    // Injected before </head>.
    let script_pos = s.find("window.__OXY_ORG__").unwrap();
    let head_close = s.find("</head>").unwrap();
    assert!(script_pos < head_close);
}

#[test]
fn splice_noop_without_head() {
    let ctx = OrgSubdomainCtx {
        org_id: Uuid::nil(),
        org_slug: "p".to_string(),
        default_workspace_id: None,
    };
    let html = b"<html><body>no head</body></html>";
    let out = splice_org_script(html, &ctx);
    assert_eq!(out, html.to_vec());
}
