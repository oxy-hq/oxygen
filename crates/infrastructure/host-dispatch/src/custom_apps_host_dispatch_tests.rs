//! `custom_apps_host_dispatch`'s tests, in their own file to keep the module under the size
//! limit (`bca.toml`).

use super::*;

// Serializes env-mutation in the URL-helper tests so they don't race
// with each other. Per Rust nightly recommendation, swap to
// `std::sync::Mutex` lazily so we don't pull in once_cell.
fn env_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

#[test]
fn parse_dev_host() {
    let got = parse_subdomain("mars--command-center.customer-apps-dev.oxygen-hq.com");
    assert_eq!(
        got,
        Some(("mars".to_string(), "command-center".to_string()))
    );
}

#[test]
fn parse_staging_host() {
    let got = parse_subdomain("acme--store.customer-apps-staging.oxygen-hq.com");
    assert_eq!(got, Some(("acme".to_string(), "store".to_string())));
}

#[test]
fn parse_prod_host_no_env_label() {
    let got = parse_subdomain("acme--store.customer-apps.oxygen-hq.com");
    assert_eq!(got, Some(("acme".to_string(), "store".to_string())));
}

#[test]
fn parse_strips_port() {
    let got = parse_subdomain("mars--command-center.customer-apps-dev.oxygen-hq.com:443");
    assert_eq!(
        got,
        Some(("mars".to_string(), "command-center".to_string()))
    );
}

#[test]
fn parse_slug_with_internal_hyphens() {
    // split_once("--") splits at FIRST occurrence — slug retains
    // any further hyphens. Round-trips correctly.
    let got = parse_subdomain("acme--my-data-app.customer-apps-dev.oxygen-hq.com");
    assert_eq!(got, Some(("acme".to_string(), "my-data-app".to_string())));
}

#[test]
fn parse_works_on_alternative_zones() {
    // The zone is not hard-coded — any `<o>--<s>.customer-apps*.X`
    // matches. Lets the same binary work on custom-branded hosts
    // that still follow the `customer-apps[-env]` second-label
    // convention.
    let got = parse_subdomain("acme--store.customer-apps.example.io");
    assert_eq!(got, Some(("acme".to_string(), "store".to_string())));
}

#[test]
fn parse_rejects_admin_host() {
    // No `--` and second label isn't `customer-apps*`.
    assert_eq!(parse_subdomain("app-dev.oxygen-hq.com"), None);
    assert_eq!(parse_subdomain("app.oxygen-hq.com"), None);
}

#[test]
fn parse_rejects_wrong_second_label() {
    // Looks similar but isn't `customer-apps*` — reject.
    assert_eq!(parse_subdomain("mars--app.customer.oxygen-hq.com"), None);
    assert_eq!(
        parse_subdomain("mars--app.custom-app.oxygen-hq.com"), // singular — typo, reject
        None
    );
}

#[test]
fn parse_rejects_missing_delimiter() {
    let got = parse_subdomain("marscommand-center.customer-apps-dev.oxygen-hq.com");
    assert_eq!(got, None);
}

#[test]
fn parse_rejects_empty_org() {
    let got = parse_subdomain("--command-center.customer-apps-dev.oxygen-hq.com");
    assert_eq!(got, None);
}

#[test]
fn parse_rejects_empty_slug() {
    let got = parse_subdomain("mars--.customer-apps-dev.oxygen-hq.com");
    assert_eq!(got, None);
}

#[test]
fn parse_rejects_multi_label_prefix() {
    // The prefix is just the FIRST label. `evil.mars--app...`
    // splits into `evil` as the first label and `mars--app...` as
    // rest — `evil` has no `--`, so it fails. A crafted prefix
    // can't ride the wildcard cert to impersonate a real app.
    let got = parse_subdomain("evil.mars--command-center.customer-apps-dev.oxygen-hq.com");
    assert_eq!(got, None);
}

#[test]
fn already_canonicalized_matches_exact_prefix() {
    // S3-source apps' baked-in asset URLs land here on the
    // subdomain. Without skipping the rewrite, the doubled-prefix
    // bug bites and the page is blank.
    assert!(already_canonicalized(
        "/customer-apps/poke-house/command-center/_next/static/x.js",
        "poke-house",
        "command-center"
    ));
    assert!(already_canonicalized(
        "/customer-apps/poke-house/command-center/",
        "poke-house",
        "command-center"
    ));
    assert!(already_canonicalized(
        "/customer-apps/poke-house/command-center",
        "poke-house",
        "command-center"
    ));
}

#[test]
fn already_canonicalized_rejects_other_apps_path() {
    // A subdomain for `mars/store` mustn't serve a path that
    // claims to be for `evil/leak` — the rewrite-and-dispatch
    // gives the operator's intended (org, slug) the only
    // authority over what's served.
    assert!(!already_canonicalized(
        "/customer-apps/evil/leak/secret",
        "mars",
        "store"
    ));
}

#[test]
fn already_canonicalized_rejects_root_or_unrelated() {
    // The common rewrite case: subdomain hit for `/`, `/_next/...`,
    // `/assets/foo.css` etc. all need to be rewritten to add the
    // canonical prefix. Don't skip.
    assert!(!already_canonicalized("/", "poke-house", "command-center"));
    assert!(!already_canonicalized(
        "/_next/static/x.js",
        "poke-house",
        "command-center"
    ));
    assert!(!already_canonicalized(
        "/assets/main.css",
        "poke-house",
        "command-center"
    ));
}

#[test]
fn already_canonicalized_rejects_partial_prefix_match() {
    // `/customer-apps/poke-houseFOO/...` shouldn't be treated as
    // belonging to `poke-house`. Only an exact path-segment match
    // counts — the `/` boundary check guards against it.
    assert!(!already_canonicalized(
        "/customer-apps/poke-houseFOO/command-center/foo",
        "poke-house",
        "command-center"
    ));
}

#[test]
fn rewrite_uri_preserves_query() {
    let original: Uri = "https://x/foo?bar=1".parse().unwrap();
    let got = rewrite_uri_path(&original, "/customer-apps/o/s/foo").unwrap();
    assert_eq!(got.path(), "/customer-apps/o/s/foo");
    assert_eq!(got.query(), Some("bar=1"));
}

#[test]
fn rewrite_uri_root_path() {
    let original: Uri = "/".parse().unwrap();
    let got = rewrite_uri_path(&original, "/customer-apps/o/s/").unwrap();
    assert_eq!(got.path(), "/customer-apps/o/s/");
    assert_eq!(got.query(), None);
}

// ── URL-helper auto-derivation ───────────────────────────────────

#[test]
fn url_helper_derives_dev() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "https://app-dev.oxygen-hq.com/api");
    }
    let got = subdomain_url_for("mars", "command-center");
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
    assert_eq!(
        got,
        Some("https://mars--command-center.customer-apps-dev.oxygen-hq.com/".to_string())
    );
}

#[test]
fn url_helper_derives_staging() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "https://app-staging.oxygen-hq.com/api");
    }
    let got = subdomain_url_for("acme", "store");
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
    assert_eq!(
        got,
        Some("https://acme--store.customer-apps-staging.oxygen-hq.com/".to_string())
    );
}

#[test]
fn url_helper_derives_prod() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "https://app.oxygen-hq.com/api");
    }
    let got = subdomain_url_for("acme", "store");
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
    assert_eq!(
        got,
        Some("https://acme--store.customer-apps.oxygen-hq.com/".to_string())
    );
}

/// Run `f` with exactly these zone variables set, the rest removed.
fn with_zone_env<T>(vars: &[(&str, &str)], f: impl FnOnce() -> T) -> T {
    const KEYS: [&str; 3] = [
        "OXY_API_URL",
        "OXY_ORG_SUBDOMAIN_ZONE",
        "OXY_CUSTOM_APPS_ZONE",
    ];
    let _g = env_lock().lock().unwrap();
    unsafe {
        for k in KEYS {
            std::env::remove_var(k);
        }
        for (k, v) in vars {
            std::env::set_var(k, v);
        }
    }
    let out = f();
    unsafe {
        for k in KEYS {
            std::env::remove_var(k);
        }
    }
    out
}

#[test]
fn url_helper_derives_dev_aip_from_the_org_zone() {
    let got = with_zone_env(
        &[
            ("OXY_API_URL", "https://aip.dev.oxy.tech/api"),
            ("OXY_ORG_SUBDOMAIN_ZONE", "dev.oxy.tech"),
        ],
        || environment_url_for(&AppEnvironment::Staging, "pokehouse-dev", "store"),
    );
    assert_eq!(
        got,
        Some("https://staging--pokehouse-dev--store.customer-apps.dev.oxy.tech/".to_string())
    );
}

#[test]
fn url_helper_explicit_zone_wins() {
    let got = with_zone_env(
        &[
            ("OXY_API_URL", "https://app-dev.oxygen-hq.com/api"),
            ("OXY_ORG_SUBDOMAIN_ZONE", "dev.oxy.tech"),
            ("OXY_CUSTOM_APPS_ZONE", ".Apps.Example.COM."),
        ],
        || subdomain_url_for("acme", "store"),
    );
    assert_eq!(
        got,
        Some("https://acme--store.apps.example.com/".to_string())
    );
}

#[test]
fn url_helper_none_without_any_zone() {
    let got = with_zone_env(&[("OXY_API_URL", "https://aip.dev.oxy.tech/api")], || {
        subdomain_url_for("acme", "store")
    });
    assert_eq!(got, None);
}

#[test]
fn a_derived_dev_host_parses_back_to_its_app() {
    let url = with_zone_env(
        &[
            ("OXY_API_URL", "https://aip.dev.oxy.tech/api"),
            ("OXY_ORG_SUBDOMAIN_ZONE", "dev.oxy.tech"),
        ],
        || environment_url_for(&AppEnvironment::Staging, "pokehouse-dev", "store"),
    )
    .expect("a zone");
    let host = url.trim_start_matches("https://").trim_end_matches('/');
    let parsed = parse_app_host(host).expect("the serve path recognises the host it minted");
    assert_eq!(parsed.environment, AppEnvironment::Staging);
    assert_eq!(
        (parsed.org_slug.as_str(), parsed.app_slug.as_str()),
        ("pokehouse-dev", "store")
    );
}

#[test]
fn url_helper_none_for_localhost() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "http://localhost:3000/api");
    }
    let got = subdomain_url_for("mars", "store");
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
    assert_eq!(got, None);
}

#[test]
fn url_helper_none_for_custom_branded_host() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "https://data.acme.com/api");
    }
    let got = subdomain_url_for("mars", "store");
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
    // First label is `data`, not `app*` — no convention to apply.
    assert_eq!(got, None);
}

#[test]
fn url_helper_none_when_api_url_unset() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
    assert_eq!(subdomain_url_for("mars", "store"), None);
}

// ── Router wiring: the rewrite MUST run before routing ───────────────
//
// Regression test for the staging/prod custom-app "blank page" bug.
//
// `Router::layer` runs middleware AFTER routing — it wraps each leaf
// service (every route AND the fallback) individually, and path
// matching happens on the ORIGINAL URI first. So a fallback-bound
// request like `/foo.js` is already routed to the static fallback
// before this middleware runs; the rewrite to
// `/customer-apps/<org>/<slug>/foo.js` is then handed straight to the
// static file server (→ admin SPA `index.html`) and never re-enters the
// router to reach `serve_dispatch`. Wrapping the WHOLE router instead
// makes the rewrite run before routing, so it can change which handler
// is selected.
#[tokio::test]
async fn subdomain_rewrite_must_run_before_routing() {
    use axum::http::Request;
    use axum::{Router, body::Body, routing::any};
    use tower::ServiceExt;

    async fn dispatch() -> &'static str {
        "DISPATCH"
    }
    async fn spa() -> &'static str {
        "ADMIN_SPA"
    }

    let host = "poke-house--command-center.customer-apps-staging.oxygen-hq.com";
    let make_req = || {
        Request::builder()
            .uri("/foo.js")
            .header("host", host)
            .body(Body::empty())
            .unwrap()
    };
    async fn body_of(resp: Response) -> Vec<u8> {
        axum::body::to_bytes(resp.into_body(), 64 * 1024)
            .await
            .unwrap()
            .to_vec()
    }

    // (1) BUGGY wiring — exactly what serve.rs does today: middleware
    //     applied via `Router::layer`. Reproduces the production
    //     symptom: `/foo.js` falls through to the admin SPA because the
    //     rewrite happened after routing.
    let buggy = Router::new()
        .route("/customer-apps/{*path}", any(dispatch))
        .fallback(spa)
        .layer(axum::middleware::from_fn_with_state(
            crate::test_support::dispatch(),
            subdomain_rewrite_middleware,
        ));
    let got = body_of(buggy.oneshot(make_req()).await.unwrap()).await;
    assert_eq!(
        got, b"ADMIN_SPA",
        "Router::layer runs after routing, so the rewrite misses serve_dispatch"
    );

    // (2) FIXED wiring — wrap the WHOLE router so the rewrite runs
    //     before routing and `/foo.js` is re-routed to the dispatch
    //     handler.
    use tower::Layer;
    let inner = Router::new()
        .route("/customer-apps/{*path}", any(dispatch))
        .fallback(spa);
    let fixed = axum::middleware::from_fn_with_state(
        crate::test_support::dispatch(),
        subdomain_rewrite_middleware,
    )
    .layer(inner);
    let got = body_of(fixed.oneshot(make_req()).await.unwrap()).await;
    assert_eq!(
        got, b"DISPATCH",
        "wrapping the whole router runs the rewrite before routing"
    );
}

// ── admin_base_url ────────────────────────────────────────────────────

#[test]
fn admin_base_url_prod_apex() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "https://app.oxygen-hq.com/api");
    }
    assert_eq!(
        admin_base_url(),
        Some("https://app.oxygen-hq.com".to_string())
    );
}

#[test]
fn admin_base_url_env_suffix() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "https://app-staging.oxygen-hq.com/api");
    }
    assert_eq!(
        admin_base_url(),
        Some("https://app-staging.oxygen-hq.com".to_string())
    );
}

#[test]
fn admin_base_url_keeps_explicit_port() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "http://localhost:3000/api");
    }
    assert_eq!(admin_base_url(), Some("http://localhost:3000".to_string()));
}

#[test]
fn admin_base_url_none_when_api_url_unset() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
    assert_eq!(admin_base_url(), None);
}

#[test]
fn app_host_bare_form_is_production() {
    assert_eq!(
        parse_app_host("acme--store.customer-apps.oxygen-hq.com"),
        Some(ParsedAppHost {
            environment: AppEnvironment::Production,
            org_slug: "acme".into(),
            app_slug: "store".into(),
        })
    );
}

#[test]
fn app_host_staging_prefix() {
    assert_eq!(
        parse_app_host("staging--acme--store.customer-apps.oxygen-hq.com"),
        Some(ParsedAppHost {
            environment: AppEnvironment::Staging,
            org_slug: "acme".into(),
            app_slug: "store".into(),
        })
    );
}

#[test]
fn app_host_dev_slot_prefix_with_port_and_cluster_label() {
    assert_eq!(
        parse_app_host("dev-luong--acme--store.customer-apps-dev.oxy.tech:5173"),
        Some(ParsedAppHost {
            environment: AppEnvironment::Dev {
                handle: "luong".into()
            },
            org_slug: "acme".into(),
            app_slug: "store".into(),
        })
    );
}

#[test]
fn app_host_rejects_unknown_or_explicit_production_prefix() {
    assert_eq!(
        parse_app_host("qa--acme--store.customer-apps.oxygen-hq.com"),
        None
    );
    // Production is only ever the bare form, so each environment has exactly one host.
    assert_eq!(
        parse_app_host("production--acme--store.customer-apps.oxygen-hq.com"),
        None
    );
}

#[test]
fn app_host_rejects_four_segments_and_empty_parts() {
    assert_eq!(
        parse_app_host("staging--a--b--c.customer-apps.oxygen-hq.com"),
        None
    );
    assert_eq!(
        parse_app_host("staging----store.customer-apps.oxygen-hq.com"),
        None
    );
    assert_eq!(
        parse_app_host("staging--acme--.customer-apps.oxygen-hq.com"),
        None
    );
}

/// Phase 1b routes every environment's host to its app; which environment
/// it is gets read separately, where it matters.
#[test]
fn parse_subdomain_routes_every_environment_to_its_app() {
    assert_eq!(
        parse_subdomain("acme--store.customer-apps.oxygen-hq.com"),
        Some(("acme".into(), "store".into()))
    );
    assert_eq!(
        parse_subdomain("staging--acme--store.customer-apps.oxygen-hq.com"),
        Some(("acme".into(), "store".into()))
    );
    assert_eq!(
        parse_subdomain("dev-luong--acme--store.customer-apps.oxygen-hq.com"),
        Some(("acme".into(), "store".into()))
    );
    assert_eq!(
        parse_subdomain("qa--acme--store.customer-apps.oxygen-hq.com"),
        None,
        "an unknown environment is not a host"
    );
}

#[tokio::test]
async fn a_staging_host_is_rewritten_to_its_apps_path() {
    use axum::http::Request;
    use axum::{Router, body::Body, routing::any};
    use tower::{Layer, ServiceExt};

    async fn echo(uri: axum::http::Uri) -> String {
        uri.path().to_string()
    }
    let inner = Router::new().route("/customer-apps/{*path}", any(echo));
    let svc = axum::middleware::from_fn_with_state(
        crate::test_support::dispatch(),
        subdomain_rewrite_middleware,
    )
    .layer(inner);
    let req = Request::builder()
        .uri("/assets/app.js")
        .header("host", "staging--acme--store.customer-apps.oxygen-hq.com")
        .body(Body::empty())
        .unwrap();
    let resp = svc.oneshot(req).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"/customer-apps/acme/store/assets/app.js");
}

#[test]
fn an_environment_whose_label_exceeds_63_bytes_has_no_host() {
    let _g = env_lock().lock().unwrap();
    unsafe {
        std::env::set_var("OXY_API_URL", "https://app.oxygen-hq.com/api");
    }
    let staging_url = environment_url_for(&AppEnvironment::Staging, "acme", "store");
    // 63 bytes exactly fits; one more does not.
    let org = "o".repeat(63 - "staging----store".len());
    let at_limit = environment_url_for(&AppEnvironment::Staging, &org, "store");
    let over = environment_url_for(&AppEnvironment::Staging, &format!("{org}x"), "store");
    let production = environment_url_for(&AppEnvironment::Production, &org, "store");
    unsafe {
        std::env::remove_var("OXY_API_URL");
    }
    assert_eq!(
        staging_url.as_deref(),
        Some("https://staging--acme--store.customer-apps.oxygen-hq.com/")
    );
    assert!(at_limit.is_some(), "a 63-byte label is a valid host");
    assert_eq!(over, None, "a 64-byte label is not");
    assert!(
        production.is_some(),
        "production's label is shorter, so the same app still has a production host"
    );
    assert_eq!(
        environment_host_label(
            &AppEnvironment::Dev {
                handle: "abcdefghijkl".into()
            },
            "acme",
            "store"
        )
        .as_deref(),
        Some("dev-abcdefghijkl--acme--store")
    );
}
