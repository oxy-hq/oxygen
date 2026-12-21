//! What the serve path writes for a request, by who presents it: a platform
//! service principal (the external monitor) is served and counted for the
//! availability SLI, and writes no view, tracking cookie or beacon row.

use super::*;
use axum::http::HeaderValue;
use oxy_authn::token::service;

/// The monitor's token, and its SHA-256 as `OXY_SERVICE_TOKENS` would name it.
const MONITOR_TOKEN: &str = "oxysvc_MonitorTokenForServeUnitTestsOnly0123456789abcdefABCD";
const MONITOR_SHA256: &str = "2aac4de93c0f52204816a2dc101d81c50df46dbf9b70f780a832f9b804ead1ca";

/// Install the monitor as the process's one service. Every test here installs
/// the same set, so the install agrees whichever runs first.
fn install_the_monitor() {
    let monitor = service::ServiceToken::new("ferret", "global_admin", MONITOR_SHA256).unwrap();
    service::install(vec![monitor]).unwrap();
}

fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (name, value) in pairs {
        h.insert(*name, HeaderValue::from_str(value).unwrap());
    }
    h
}

fn monitor() -> HeaderMap {
    headers(&[("x-api-key", MONITOR_TOKEN)])
}

/// A signed-in person's browser: what the serve path sees once the session
/// cookie has authenticated them (the value is never read here).
fn person() -> HeaderMap {
    headers(&[("cookie", "oxy_session=a.b.c")])
}

#[test]
fn a_monitor_page_load_is_counted_for_the_sli_and_writes_no_view() {
    install_the_monitor();
    assert!(oxy_authn::token::presents_service_principal(&monitor()));
    for rest in ["", "orders/", "index.html"] {
        let recording = Recording::of(true, &monitor(), rest, StatusCode::OK);
        assert_eq!(
            recording,
            Recording {
                serve_event: true,
                view: false,
            },
            "{rest:?}"
        );
    }
    assert!(!is_a_visit(&monitor()), "and its beacon writes no row");
}

#[test]
fn a_person_page_load_is_a_view() {
    install_the_monitor();
    for status in [StatusCode::OK, StatusCode::NOT_MODIFIED] {
        let recording = Recording::of(true, &person(), "", status);
        assert_eq!(
            recording,
            Recording {
                serve_event: true,
                view: true,
            },
            "{status}"
        );
    }
    assert!(is_a_visit(&person()));
    // An asset, and a page that was not served, are served requests and no view.
    for (rest, status) in [
        ("assets/app.js", StatusCode::OK),
        ("", StatusCode::NOT_FOUND),
    ] {
        let recording = Recording::of(true, &person(), rest, status);
        assert!(
            recording.serve_event && !recording.view,
            "{rest:?} {status}"
        );
    }
}

#[test]
fn the_checker_and_a_prefetch_write_nothing() {
    install_the_monitor();
    let nothing = Recording {
        serve_event: false,
        view: false,
    };
    // `usage` false is the checker (`ServeContext::records_usage`).
    assert_eq!(Recording::of(false, &person(), "", StatusCode::OK), nothing);
    let mut hover = person();
    hover.insert("sec-purpose", HeaderValue::from_static("prefetch"));
    assert_eq!(Recording::of(true, &hover, "", StatusCode::OK), nothing);
}
