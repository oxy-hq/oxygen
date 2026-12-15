//! Unit tests for `frontline_devices.rs`, in a file of their own so the module
//! does not grow past its recorded size (`.bca-baseline.toml`, `bca.toml`).

use super::*;

#[test]
fn digest_comparison_rejects_length_and_content_mismatches() {
    let a = sha256_hex("secret");
    assert!(digest_eq(&a, &sha256_hex("secret")));
    assert!(!digest_eq(&a, &sha256_hex("secret2")));
    assert!(!digest_eq(&a, &a[..10]));
}

#[test]
fn a_cookie_gated_response_is_marked_uncacheable() {
    let mut r = Json(serde_json::json!({ "bound": false })).into_response();
    no_store(&mut r);
    assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store, private");
    assert_eq!(r.headers()[header::VARY], "Cookie");
}

#[test]
fn the_confirm_page_escapes_what_it_prints() {
    assert_eq!(
        escape("Front <counter> & \"bar\""),
        "Front &lt;counter&gt; &amp; &quot;bar&quot;"
    );
}

#[test]
fn the_enrol_link_is_minted_on_the_host_a_cli_arrived_on() {
    let mut h = HeaderMap::new();
    h.insert(header::HOST, HeaderValue::from_static("aip.dev.oxy.tech"));
    h.insert("x-forwarded-proto", HeaderValue::from_static("https"));
    assert_eq!(enrol_link_base(&h), "https://aip.dev.oxy.tech");
    // A browser's Origin still wins, as everywhere else.
    h.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://app.oxygen-hq.com"),
    );
    assert_eq!(enrol_link_base(&h), "https://app.oxygen-hq.com");
    // Nothing at all: the helper's fallback, unchanged.
    assert_eq!(enrol_link_base(&HeaderMap::new()), "http://localhost:3000");
}

/// The default is thirty minutes, and it has to be a value the writers
/// would accept — a default outside its own bounds is one an admin can
/// never type back in, and `effective_idle_timeout` would hand it out while
/// `validate_idle_timeout` refused it.
#[test]
fn the_default_is_thirty_minutes_inside_its_own_bounds() {
    assert_eq!(
        DEFAULT_IDLE_TIMEOUT_SECONDS, 1800,
        "the stores' agreed idle sign-out is 30 minutes"
    );
    assert_eq!(
        validate_idle_timeout(Some(DEFAULT_IDLE_TIMEOUT_SECONDS)).unwrap(),
        Some(DEFAULT_IDLE_TIMEOUT_SECONDS as i32),
        "an admin must be able to ask for the default explicitly"
    );
    assert_eq!(
        effective_idle_timeout(Some(DEFAULT_IDLE_TIMEOUT_SECONDS as i32)),
        DEFAULT_IDLE_TIMEOUT_SECONDS,
        "and a row holding it must read back as itself, not be clamped away"
    );
}

/// NULL is the default, not "no timeout". Every kiosk enrolled before the
/// column existed reads as the default, which is what makes the column
/// nullable instead of a backfill.
#[test]
fn an_unset_idle_timeout_reads_as_the_default() {
    assert_eq!(
        effective_idle_timeout(None),
        DEFAULT_IDLE_TIMEOUT_SECONDS,
        "an unset column must not read as 'never sign out'"
    );
    assert_eq!(effective_idle_timeout(Some(900)), 900);
    // A hand-written row cannot turn the timeout into ~4 billion seconds
    // by wrapping, nor into something that signs a worker out mid-tap.
    assert_eq!(
        effective_idle_timeout(Some(-1)),
        DEFAULT_IDLE_TIMEOUT_SECONDS
    );
    assert_eq!(
        effective_idle_timeout(Some(1)),
        DEFAULT_IDLE_TIMEOUT_SECONDS
    );
    // ...nor into one the shift session outlives.
    assert_eq!(
        effective_idle_timeout(Some(IDLE_TIMEOUT_MAX_SECONDS as i32 + 1)),
        DEFAULT_IDLE_TIMEOUT_SECONDS
    );
    assert_eq!(
        effective_idle_timeout(Some(IDLE_TIMEOUT_MAX_SECONDS as i32)),
        IDLE_TIMEOUT_MAX_SECONDS
    );
}

#[test]
fn an_idle_timeout_outside_the_usable_range_is_refused() {
    // Omitted stays omitted: the row must not freeze a copy of today's
    // default, or changing the default would leave old kiosks behind.
    assert_eq!(validate_idle_timeout(None).unwrap(), None);
    assert_eq!(validate_idle_timeout(Some(300)).unwrap(), Some(300));
    assert_eq!(
        validate_idle_timeout(Some(IDLE_TIMEOUT_MIN_SECONDS)).unwrap(),
        Some(IDLE_TIMEOUT_MIN_SECONDS as i32)
    );
    assert_eq!(
        validate_idle_timeout(Some(IDLE_TIMEOUT_MAX_SECONDS)).unwrap(),
        Some(IDLE_TIMEOUT_MAX_SECONDS as i32)
    );
    // Zero is ambiguous ("instantly" or "never"), so it is refused rather
    // than guessed at; past the shift length it could never fire.
    for bad in [0, 1, IDLE_TIMEOUT_MAX_SECONDS + 1, u32::MAX] {
        assert!(
            matches!(
                validate_idle_timeout(Some(bad)),
                Err(DeviceError::BadIdleTimeout)
            ),
            "{bad} should not be storable"
        );
    }
}

/// The ceiling is the shift, not a second copy of twelve.
#[test]
fn the_idle_ceiling_tracks_the_shift_length() {
    assert_eq!(
        IDLE_TIMEOUT_MAX_SECONDS as i64,
        super::super::frontline::SHIFT_HOURS * 3600
    );
}

/// The PATCH body has to carry three states, not two.
///
/// "Leave it alone", "put this tablet back on the platform default" and
/// "make it 900 seconds" are three different requests, and the middle one
/// is the whole reason a kiosk no longer has to be re-enrolled to change
/// its sign-out. A plain `Option` folds `null` into absent and quietly
/// deletes that request — which is why the field is a double option and
/// why this asserts on the wire form rather than on the struct.
#[test]
fn a_patch_body_tells_absent_from_null_from_a_number() {
    let parse = |s: &str| {
        serde_json::from_str::<UpdateDeviceRequest>(s)
            .expect("a PATCH body")
            .idle_timeout_seconds
    };
    assert_eq!(parse("{}"), None, "absent must leave the row alone");
    assert_eq!(
        parse(r#"{"idle_timeout_seconds":null}"#),
        Some(None),
        "null must be expressible, or nothing can go back to the default"
    );
    assert_eq!(parse(r#"{"idle_timeout_seconds":900}"#), Some(Some(900)));
    // A body that only renames says nothing about the timeout.
    assert_eq!(parse(r#"{"name":"Counter 1"}"#), None);
}

/// A number the wire type cannot hold never reaches the bounds check.
///
/// `idle_timeout_seconds` is a `u32`, so `-1`, `1.5` and anything past
/// `u32::MAX` are refused inside axum's `Json` extractor: `422`, with
/// axum's own plain-text body rather than `{"error": …}`. The `400` and its
/// bounds sentence are for a whole number out of range. Pinned because the
/// route's docs (here, `types/frontline.ts`, `frontline-identity.md`) say
/// which is which.
#[tokio::test]
async fn a_timeout_the_wire_type_cannot_hold_is_the_extractors_422() {
    use axum::extract::FromRequest;
    for body in [
        r#"{"idle_timeout_seconds":-1}"#,
        r#"{"idle_timeout_seconds":1.5}"#,
        r#"{"idle_timeout_seconds":4294967296}"#,
    ] {
        let req = axum::http::Request::builder()
            .method("PATCH")
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body))
            .expect("request");
        let refused = Json::<UpdateDeviceRequest>::from_request(req, &())
            .await
            .expect_err("not a u32, so not a body");
        assert_eq!(
            refused.into_response().status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}"
        );
    }
}

/// One name rule, shared by enrolment and rename — a rename that accepted
/// what enrolment refuses would leave a kiosk nobody can pick out of a list.
#[test]
fn a_kiosk_name_is_trimmed_and_never_blank() {
    assert_eq!(validate_name("  Front counter  ").unwrap(), "Front counter");
    for bad in ["", "   ", &"x".repeat(NAME_MAX_CHARS + 1)] {
        assert!(matches!(validate_name(bad), Err(DeviceError::BadName)));
    }
    assert!(validate_name(&"x".repeat(NAME_MAX_CHARS)).is_ok());
}

#[test]
fn a_secret_is_long_and_never_repeats() {
    let a = random_secret();
    assert_eq!(a.len(), 64);
    assert_ne!(a, random_secret());
}

fn org_row() -> organizations::Model {
    let now = Utc::now().fixed_offset();
    organizations::Model {
        id: Uuid::new_v4(),
        name: "Poke House".into(),
        slug: "poke-house".into(),
        logo: None,
        logo_content_type: None,
        created_at: now,
        updated_at: now,
    }
}

/// The kiosk is told its own id, so Settings → Crew can mark "This
/// browser" — and the rest of the body is what it always was.
#[test]
fn a_bound_kiosk_is_told_its_own_id() {
    let device = BoundDevice {
        id: Uuid::new_v4(),
        org_id: Uuid::new_v4(),
        name: "Front counter".into(),
        return_to: None,
        location_id: None,
        idle_timeout_seconds: DEFAULT_IDLE_TIMEOUT_SECONDS,
    };
    let org = org_row();
    let body = bound_status_json(&device, &org, None, None);
    assert_eq!(body["id"], serde_json::json!(device.id));
    assert_eq!(body["bound"], true);
    assert_eq!(body["org"], "poke-house");
    assert_eq!(body["device"], "Front counter");
    assert_eq!(body["idleTimeoutSeconds"], DEFAULT_IDLE_TIMEOUT_SECONDS);
}

/// The kiosk is told whose session cookie it carries — null, not absent,
/// when none, so the web app can tell "signed out" from an older server.
#[test]
fn a_bound_kiosk_is_told_whose_session_its_cookie_carries() {
    let device = BoundDevice {
        id: Uuid::new_v4(),
        org_id: Uuid::new_v4(),
        name: "Front counter".into(),
        return_to: None,
        location_id: None,
        idle_timeout_seconds: DEFAULT_IDLE_TIMEOUT_SECONDS,
    };
    let org = org_row();
    let signed_in = bound_status_json(&device, &org, None, Some("user-a".into()));
    assert_eq!(signed_in["sessionUserId"], "user-a");
    let signed_out = bound_status_json(&device, &org, None, None);
    assert!(signed_out.get("sessionUserId").is_some_and(|v| v.is_null()));
}

async fn page_text(resp: Response) -> String {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("page body");
    String::from_utf8(bytes.to_vec()).expect("utf-8 page")
}

#[tokio::test]
async fn the_enrol_page_names_a_signed_in_account_and_asks_to_enroll_anyway() {
    let resp = confirm_page("Front counter", "tok", Some("robert@<oxy>.tech"), false);
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-store, private");
    let page = page_text(resp).await;
    assert!(
        page.contains("signed in to Oxygen as robert@&lt;oxy&gt;.tech in this browser"),
        "the account is named, escaped: {page}"
    );
    assert!(page.contains("every Oxygen app"), "{page}");
    assert!(page.contains("Settings \u{2192} Crew"), "{page}");
    assert!(page.contains("private window"), "{page}");
    assert!(page.contains(">Enroll anyway</button>"), "{page}");
    assert!(!page.contains("Enroll this tablet</button>"), "{page}");
    // Still a confirm page: the bind is the form's POST, not this GET.
    assert!(page.contains("method=\"post\""), "{page}");
}

#[tokio::test]
async fn the_enrol_page_without_an_account_is_the_plain_one() {
    let page = page_text(confirm_page("Front <counter>", "t\"ok", None, false)).await;
    assert!(page.contains("Front &lt;counter&gt;"), "{page}");
    assert!(page.contains("value=\"t&quot;ok\""), "{page}");
    assert!(page.contains(">Enroll this tablet</button>"), "{page}");
    assert!(!page.contains("signed-in-warning"), "{page}");
    assert!(!page.contains("Enroll anyway"), "{page}");
    assert!(!page.contains("replaces-warning"), "{page}");
}

/// A re-enrol link says, before the button, that the tablet holding the
/// kiosk stops signing crew in — the one thing the person opening it on a
/// new install cannot see from where they stand.
#[tokio::test]
async fn a_re_enrol_page_says_it_replaces_the_tablet_holding_the_kiosk() {
    let page = page_text(confirm_page("Front <counter>", "tok", None, true)).await;
    assert!(page.contains("id=\"replaces-warning\""), "{page}");
    assert!(
        page.contains("This replaces the tablet enrolled as \u{201c}Front &lt;counter&gt;\u{201d}"),
        "{page}"
    );
    assert!(page.contains("method=\"post\""), "{page}");
}
