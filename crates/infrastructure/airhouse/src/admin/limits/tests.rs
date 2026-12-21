//! The bounds, the engine's validation ported as an oracle, and the status
//! mapping.

use super::*;
use proptest::prelude::*;

// ── The engine's rule, ported verbatim from
// `airhouse-controlplane/src/tenant_limits.rs` (`validate`/`check` with a pod
// that has no ceilings, which is the part Oxy can know). It is the oracle: if
// the engine's bounds move, this is the one place to change and the
// properties say what else disagrees.

mod engine {
    pub const MAX_CONCURRENT_QUERIES_BOUND: i64 = 10_000;
    pub const QUERY_TIMEOUT_SECS_BOUND: i64 = 86_400;
    pub const MAX_RESULT_ROWS_BOUND: i64 = 1_000_000_000;

    pub fn check(name: &str, value: Option<i64>, bound: i64) -> Result<(), String> {
        let Some(v) = value else { return Ok(()) };
        if v < 1 {
            return Err(format!(
                "{name} must be a positive integer (got {v}); send null to remove the override"
            ));
        }
        if v > bound {
            return Err(format!("{name} must be at most {bound} (got {v})"));
        }
        Ok(())
    }

    pub fn validate(o: &super::LimitOverrides) -> Result<(), String> {
        check(
            "max_concurrent_queries",
            o.max_concurrent_queries,
            MAX_CONCURRENT_QUERIES_BOUND,
        )?;
        check(
            "query_timeout_secs",
            o.query_timeout_secs,
            QUERY_TIMEOUT_SECS_BOUND,
        )?;
        check("max_result_rows", o.max_result_rows, MAX_RESULT_ROWS_BOUND)
    }
}

fn only(field: usize, v: i64) -> LimitOverrides {
    let mut o = LimitOverrides::default();
    match field {
        0 => o.max_concurrent_queries = Some(v),
        1 => o.query_timeout_secs = Some(v),
        _ => o.max_result_rows = Some(v),
    }
    o
}

const BOUNDS: [i64; 3] = [
    MAX_CONCURRENT_QUERIES_BOUND,
    QUERY_TIMEOUT_SECS_BOUND,
    MAX_RESULT_ROWS_BOUND,
];

#[test]
fn the_bounds_are_the_engines() {
    assert_eq!(MAX_CONCURRENT_QUERIES_BOUND, 10_000);
    assert_eq!(QUERY_TIMEOUT_SECS_BOUND, 86_400);
    assert_eq!(MAX_RESULT_ROWS_BOUND, 1_000_000_000);
    assert_eq!(
        MAX_CONCURRENT_QUERIES_BOUND,
        engine::MAX_CONCURRENT_QUERIES_BOUND
    );
    assert_eq!(QUERY_TIMEOUT_SECS_BOUND, engine::QUERY_TIMEOUT_SECS_BOUND);
    assert_eq!(MAX_RESULT_ROWS_BOUND, engine::MAX_RESULT_ROWS_BOUND);
}

#[test]
fn zero_one_max_and_max_plus_one_at_every_limit() {
    for (field, bound) in BOUNDS.into_iter().enumerate() {
        assert!(validate(&only(field, 0)).is_err(), "0 at {field}");
        assert!(validate(&only(field, -1)).is_err(), "-1 at {field}");
        assert!(validate(&only(field, i64::MIN)).is_err(), "MIN at {field}");
        assert!(validate(&only(field, 1)).is_ok(), "1 at {field}");
        assert!(validate(&only(field, bound)).is_ok(), "max at {field}");
        assert!(
            validate(&only(field, bound + 1)).is_err(),
            "max+1 at {field}"
        );
        assert!(validate(&only(field, i64::MAX)).is_err(), "MAX at {field}");
    }
}

#[test]
fn nothing_set_is_valid_and_clears_every_override() {
    assert!(validate(&LimitOverrides::default()).is_ok());
}

#[test]
fn the_message_names_the_limit_and_the_bound() {
    let e = validate(&only(1, 86_401)).unwrap_err();
    assert_eq!(e, "query_timeout_secs must be at most 86400 (got 86401)");
    let e = validate(&only(0, 0)).unwrap_err();
    assert!(
        e.contains("max_concurrent_queries") && e.contains("positive"),
        "{e}"
    );
}

#[test]
fn the_first_bad_limit_is_the_one_named_in_the_engines_order() {
    let o = LimitOverrides {
        max_concurrent_queries: Some(0),
        query_timeout_secs: Some(0),
        max_result_rows: Some(0),
    };
    assert!(
        validate(&o)
            .unwrap_err()
            .starts_with("max_concurrent_queries")
    );
    let o = LimitOverrides {
        max_concurrent_queries: Some(1),
        query_timeout_secs: Some(0),
        max_result_rows: Some(0),
    };
    assert!(validate(&o).unwrap_err().starts_with("query_timeout_secs"));
}

fn any_value() -> impl Strategy<Value = Option<i64>> {
    prop_oneof![
        Just(None),
        // The edges a wide draw rarely lands on, then the whole range.
        prop::sample::select(vec![
            0,
            1,
            2,
            -1,
            i64::MIN,
            i64::MAX,
            MAX_CONCURRENT_QUERIES_BOUND,
            MAX_CONCURRENT_QUERIES_BOUND + 1,
            QUERY_TIMEOUT_SECS_BOUND,
            QUERY_TIMEOUT_SECS_BOUND + 1,
            MAX_RESULT_ROWS_BOUND,
            MAX_RESULT_ROWS_BOUND + 1,
        ])
        .prop_map(Some),
        (-5i64..=(MAX_RESULT_ROWS_BOUND + 5)).prop_map(Some),
        any::<i64>().prop_map(Some),
    ]
}

proptest! {
    /// Oxy accepts exactly what the engine's `validate` accepts, and says the
    /// same words when it does not.
    #[test]
    fn oxy_validates_exactly_as_the_engine_does(
        a in any_value(), b in any_value(), c in any_value(),
    ) {
        let o = LimitOverrides {
            max_concurrent_queries: a,
            query_timeout_secs: b,
            max_result_rows: c,
        };
        prop_assert_eq!(validate(&o), engine::validate(&o));
    }

    /// Each limit alone: accepted exactly on `1..=bound`. Half the draws sit within two of
    /// 0 or of the bound, where an off-by-one lives; the rest cover all of `i64`.
    #[test]
    fn a_single_limit_is_accepted_exactly_inside_its_range(
        field in 0usize..3, wild in any::<i64>(), near in -2i64..=2,
        at_top in any::<bool>(), edge in any::<bool>(),
    ) {
        let bound = BOUNDS[field];
        let v = match (edge, at_top) {
            (false, _) => wild,
            (true, false) => near,
            (true, true) => bound + near,
        };
        prop_assert_eq!(validate(&only(field, v)).is_ok(), (1..=bound).contains(&v));
    }
}

// ── The status mapping.

/// What each status must become, written without looking at `refusal`.
#[derive(Debug, PartialEq, Eq)]
enum Class {
    Invalid,
    TenantUnknown,
    NoRoute,
    Unauthorized,
    Forbidden,
    Upstream,
}

fn class(e: &LimitsError) -> Class {
    match e {
        LimitsError::Invalid(_) => Class::Invalid,
        LimitsError::TenantUnknown(_) => Class::TenantUnknown,
        LimitsError::NoRoute => Class::NoRoute,
        LimitsError::Unauthorized => Class::Unauthorized,
        LimitsError::Forbidden => Class::Forbidden,
        LimitsError::Upstream(_) => Class::Upstream,
    }
}

fn expected(status: u16, body_is_engine_error: bool) -> Class {
    match status {
        400 => Class::Invalid,
        404 if body_is_engine_error => Class::TenantUnknown,
        404 | 405 => Class::NoRoute,
        401 => Class::Unauthorized,
        403 => Class::Forbidden,
        _ => Class::Upstream,
    }
}

#[test]
fn each_documented_answer_has_its_outcome() {
    let tenant = r#"{"error":"no such tenant: acme"}"#;
    let cases = [
        (
            400,
            r#"{"error":"max_result_rows must be at most 5 (got 6)"}"#,
            Class::Invalid,
        ),
        (404, tenant, Class::TenantUnknown),
        (404, "", Class::NoRoute),
        (404, "<html>not found</html>", Class::NoRoute),
        (404, r#"{"detail":"x"}"#, Class::NoRoute),
        (405, "", Class::NoRoute),
        (401, r#"{"error":"unauthorized"}"#, Class::Unauthorized),
        (403, "", Class::Forbidden),
        (500, r#"{"error":"database error"}"#, Class::Upstream),
        (502, "", Class::Upstream),
        (503, "", Class::Upstream),
        (201, "", Class::Upstream),
        (204, "", Class::Upstream),
        (429, "", Class::Upstream),
    ];
    for (status, body, want) in cases {
        assert_eq!(class(&refusal(status, body)), want, "{status} {body:?}");
    }
}

#[test]
fn the_engines_own_400_text_is_passed_through() {
    let body = r#"{"error":"query_timeout_secs must be at most 300, this deployment's own limit (got 301); an override can lower a limit but not raise it past that"}"#;
    match refusal(400, body) {
        LimitsError::Invalid(m) => assert!(m.contains("this deployment's own limit"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_400_with_no_text_still_says_something() {
    match refusal(400, "") {
        LimitsError::Invalid(m) => assert!(!m.is_empty()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_5xx_names_its_status_and_the_engines_words() {
    match refusal(500, r#"{"error":"database error"}"#) {
        LimitsError::Upstream(m) => assert_eq!(m, "Airhouse answered 500: database error"),
        other => panic!("{other:?}"),
    }
    match refusal(502, "") {
        LimitsError::Upstream(m) => assert_eq!(m, "Airhouse answered 502"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_long_body_is_cut_to_a_message() {
    let body = "x".repeat(10_000);
    match refusal(500, &body) {
        LimitsError::Upstream(m) => assert!(m.len() < 400, "{}", m.len()),
        other => panic!("{other:?}"),
    }
}

/// Statuses a draw over 100..=599 lands on once in 500, so the ones the mapping
/// is about are drawn on purpose, alongside the whole range.
fn any_status() -> impl Strategy<Value = u16> {
    prop_oneof![
        prop::sample::select(vec![
            200u16, 201, 204, 400, 401, 403, 404, 405, 429, 500, 502, 503
        ]),
        100u16..=599,
    ]
}

fn any_body() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(String::new()),
        Just("<html>nope</html>".to_string()),
        ".{0,400}"
    ]
}

proptest! {
    /// Total: every status and every body maps to the one documented outcome,
    /// never a panic, and the same input always the same one.
    #[test]
    fn every_answer_maps_to_exactly_one_documented_outcome(
        status in any_status(), body in any_body(), engine_json in any::<bool>(),
    ) {
        let body = if engine_json {
            serde_json::json!({ "error": body }).to_string()
        } else {
            body
        };
        let got = refusal(status, &body);
        prop_assert_eq!(class(&got), expected(status, engine_json), "{} {:?}", status, body);
        prop_assert_eq!(&got, &refusal(status, &body));
    }

    /// Any u16, even one no server sends, is still an outcome.
    #[test]
    fn any_status_at_all_is_an_outcome(status in any::<u16>(), body in "\\PC{0,64}") {
        let _ = refusal(status, &body);
    }

    /// The message never grows past what the console should show.
    #[test]
    fn messages_are_bounded(status in 100u16..=599, body in ".{0,2000}") {
        let m = match refusal(status, &body) {
            LimitsError::Invalid(m) | LimitsError::TenantUnknown(m) | LimitsError::Upstream(m) => m,
            _ => String::new(),
        };
        prop_assert!(m.chars().count() <= MAX_MESSAGE_LEN + 40);
    }
}

// ── The wire shapes.

/// Whatever is set and whatever is not, the body names all three limits and
/// nothing else: a limit left out would read as "clear" only by the engine's
/// leniency, and an extra key is refused by its `deny_unknown_fields`.
#[test]
fn a_put_body_has_exactly_the_three_engine_keys() {
    let cases = [
        LimitOverrides::default(),
        LimitOverrides {
            max_concurrent_queries: Some(4),
            ..Default::default()
        },
        LimitOverrides {
            query_timeout_secs: Some(4),
            ..Default::default()
        },
        LimitOverrides {
            max_result_rows: Some(9),
            ..Default::default()
        },
        LimitOverrides {
            max_concurrent_queries: Some(4),
            query_timeout_secs: Some(5),
            max_result_rows: Some(9),
        },
    ];
    for o in cases {
        let v = serde_json::to_value(o).unwrap();
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "max_concurrent_queries",
                "max_result_rows",
                "query_timeout_secs"
            ],
            "{o:?}"
        );
    }
    let v = serde_json::to_value(LimitOverrides::default()).unwrap();
    assert!(v.as_object().unwrap().values().all(|x| x.is_null()));
}

#[test]
fn the_engines_answer_is_read_and_unknown_fields_are_ignored() {
    let body = serde_json::json!({
        "tenant": "acme",
        "override": {"max_concurrent_queries": 1, "query_timeout_secs": null, "max_result_rows": null},
        "default": {"max_concurrent_queries": 16, "query_timeout_secs": 300, "max_result_rows": 10_000_000},
        "ceiling": {"max_concurrent_queries": 256, "query_timeout_secs": 300, "max_result_rows": null},
        "effective": {"max_concurrent_queries": 1, "query_timeout_secs": 300, "max_result_rows": 10_000_000},
        "updated_at": "2026-12-20T09:30:00Z",
        "a_field_from_the_future": true
    });
    let l: TenantLimits = serde_json::from_value(body).unwrap();
    assert_eq!(l.overrides.max_concurrent_queries, Some(1));
    assert_eq!(l.overrides.query_timeout_secs, None);
    assert_eq!(l.ceiling.max_result_rows, None, "null is unlimited");
    assert_eq!(l.effective.max_concurrent_queries, Some(1));
    assert_eq!(l.updated_at.as_deref(), Some("2026-12-20T09:30:00Z"));
}

#[test]
fn oxy_serves_the_override_as_overrides() {
    let l = TenantLimits {
        tenant: "acme".into(),
        overrides: LimitOverrides::default(),
        default: LimitView::default(),
        ceiling: LimitView::default(),
        effective: LimitView::default(),
        updated_at: None,
    };
    let v = serde_json::to_value(&l).unwrap();
    assert!(v.get("overrides").is_some());
    assert!(v.get("override").is_none());
}
