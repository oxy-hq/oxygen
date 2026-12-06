use axum::http::{HeaderMap, HeaderValue, Method};
use oxy_shared::read_plane::{
    INVALIDATION_VERSION, Invalidation, Plane, RelationKey, Scope, Uncacheable,
};
use uuid::Uuid;

use super::*;
use crate::custom_apps_functions::read_plane::local;

fn manifest(json: serde_json::Value) -> FunctionManifestEntry {
    serde_json::from_value(json).expect("an entry")
}

fn recorded(status: &'static str, http_status: u16, body: &str) -> Recorded {
    Recorded {
        status,
        error: None,
        body: body.to_string(),
        http_status,
        duration_ms: 1,
        logs: Vec::new(),
        memory_limit: false,
        read_set: None,
    }
}

/// A successful run of a `readOnly` function whose host recorded `read_set`.
fn recorded_reading(body: &str, read_set: ReadSet) -> Recorded {
    Recorded {
        read_set: Some(read_set),
        ..recorded("success", 200, body)
    }
}

fn orders_table() -> RelationKey {
    RelationKey::new(Plane::Oltp, "production", Some("app"), Some("orders"))
}

fn reads_orders() -> ReadSet {
    ReadSet {
        relations: [orders_table()].into_iter().collect(),
        ..ReadSet::default()
    }
}

fn key() -> FnCacheKey {
    FnCacheKey {
        project_id: Uuid::new_v4(),
        app_id: Uuid::new_v4(),
        env: "production".into(),
        pin_scope: String::new(),
        build_id: Uuid::new_v4(),
        function: "orders".into(),
        viewer: [1; 32],
        body: body_digest(b"{}"),
    }
}

fn lookup(key: FnCacheKey) -> Lookup {
    Lookup {
        key,
        org_id: Uuid::new_v4(),
        max_age: Duration::from_secs(30),
        settled: true,
    }
}

fn query_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(wire::MODE_HEADER, HeaderValue::from_static("query"));
    headers
}

#[test]
fn query_mode_on_a_function_that_may_write_is_refused() {
    let (method, uri, body) = (
        Method::POST,
        "/fn/orders".parse().unwrap(),
        Default::default(),
    );
    let headers = query_headers();
    let request = RouteRequest {
        method: &method,
        uri: &uri,
        headers: &headers,
        body: &body,
        function_name: "orders",
    };
    let writer = manifest(serde_json::json!({}));
    let refused = refuse_writer(&request, &writer).expect_err("a writer is refused");
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    assert!(refuse_writer(&request, &manifest(serde_json::json!({ "readOnly": true }))).is_ok());
    let plain = HeaderMap::new();
    let request = RouteRequest {
        headers: &plain,
        ..request
    };
    assert!(
        refuse_writer(&request, &writer).is_ok(),
        "a call that is not query mode is not the read plane's"
    );
}

#[test]
fn only_a_reactive_function_outside_a_sandbox_is_looked_up() {
    let reactive = manifest(serde_json::json!({
        "readOnly": true,
        "reactive": { "maxAgeSeconds": 30 },
    }));
    assert_eq!(
        reactive_max_age(&reactive, &AppEnvironment::Production),
        Some(Duration::from_secs(30))
    );
    assert!(reactive_max_age(&reactive, &AppEnvironment::Staging).is_some());
    assert!(
        reactive_max_age(
            &reactive,
            &AppEnvironment::Dev {
                handle: "ada".into()
            }
        )
        .is_none(),
        "a dev sandbox is never cached or observed"
    );
    let not_reactive = manifest(serde_json::json!({ "readOnly": true }));
    assert!(reactive_max_age(&not_reactive, &AppEnvironment::Production).is_none());
}

#[cfg(feature = "custom-app-functions")]
#[test]
fn a_query_mode_run_sees_content_type_alone() {
    let mut headers = query_headers();
    headers.insert("content-type", HeaderValue::from_static("application/json"));
    headers.insert("x-tenant", HeaderValue::from_static("a"));
    let seen = run_headers(true, &headers);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen["content-type"], "application/json");
    assert!(run_headers(false, &headers).contains_key("x-tenant"));
}

#[test]
fn a_run_with_no_recorded_read_set_is_not_kept() {
    assert_eq!(
        classify(&recorded("success", 200, "[1]")).unwrap_err(),
        Uncacheable::UnclassifiedOp
    );
    assert_eq!(
        classify(&recorded("success", 403, "{}")).unwrap_err(),
        Uncacheable::NonSuccess
    );
    assert_eq!(
        classify(&recorded("error", 0, "")).unwrap_err(),
        Uncacheable::NonSuccess
    );
    let large = "x".repeat(MAX_BODY_BYTES);
    assert_eq!(
        classify(&recorded_reading(&large, ReadSet::default())).unwrap_err(),
        Uncacheable::TooLarge
    );
}

#[test]
fn a_recorded_read_set_is_what_a_run_is_kept_under() {
    let read = reads_orders();
    assert_eq!(
        classify(&recorded_reading("[1]", read.clone())).unwrap(),
        read
    );
    let marked = ReadSet {
        uncacheable: Some(Uncacheable::TooLarge),
        ..reads_orders()
    };
    assert_eq!(
        classify(&recorded_reading("[1]", marked)).unwrap_err(),
        Uncacheable::TooLarge,
        "the host's reason is the run's"
    );
}

#[test]
fn a_cap_shortens_the_max_age() {
    let capped = ReadSet {
        ttl_cap_secs: Some(60),
        ..ReadSet::default()
    };
    assert_eq!(
        Kept::new(Duration::from_secs(300), capped.clone()).ttl,
        Duration::from_secs(60)
    );
    assert_eq!(
        Kept::new(Duration::from_secs(30), capped).ttl,
        Duration::from_secs(30)
    );
    assert_eq!(
        Kept::new(Duration::from_secs(30), ReadSet::default()).ttl,
        Duration::from_secs(30)
    );
}

#[test]
fn an_unclassified_miss_says_why_and_stores_nothing() {
    let k = key();
    let guard = local::lead(&k);
    let stamp = keep(
        &lookup(k.clone()),
        Step::Store(guard, CacheStatus::Miss),
        &recorded("success", 200, "[1]"),
    );
    assert_eq!(
        stamp.status,
        CacheStatus::Uncacheable(Uncacheable::UnclassifiedOp)
    );
    assert_eq!(stamp.etag, Some(etag_of(200, b"[1]")));
    assert!(stamp.deps.is_none() && stamp.max_age.is_none());
    assert!(local::peek(&k).is_none());
}

#[test]
fn a_recorded_uncacheable_read_set_reports_its_reason_and_stores_nothing() {
    let k = key();
    let marked = ReadSet {
        uncacheable: Some(Uncacheable::TooLarge),
        ..reads_orders()
    };
    let stamp = keep(
        &lookup(k.clone()),
        Step::Store(local::lead(&k), CacheStatus::Miss),
        &recorded_reading("[1]", marked),
    );
    assert_eq!(
        stamp.status,
        CacheStatus::Uncacheable(Uncacheable::TooLarge)
    );
    assert!(stamp.deps.is_none() && stamp.max_age.is_none());
    assert!(local::peek(&k).is_none());
}

#[test]
fn a_recorded_cacheable_read_set_is_stored_and_a_write_to_it_drops_it() {
    let looked = lookup(key());
    let k = &looked.key;
    let stamp = keep(
        &looked,
        Step::Store(local::lead(k), CacheStatus::Miss),
        &recorded_reading("[1]", reads_orders()),
    );
    assert_eq!(stamp.status, CacheStatus::Miss);
    assert_eq!(stamp.max_age, Some(30));
    assert!(stamp.deps.is_some_and(|d| !d.is_empty()), "deps stamped");
    let stored = local::peek(k).expect("a recorded cacheable read set is kept");
    assert_eq!(stored.body.as_ref(), b"[1]");
    assert_eq!(stored.read_set, reads_orders());

    let write = |table: &str| Invalidation {
        v: INVALIDATION_VERSION,
        project_id: k.project_id,
        source: "test".into(),
        scope: Scope::Relations(vec![RelationKey::new(
            Plane::Oltp,
            "production",
            Some("app"),
            Some(table),
        )]),
    };
    local::apply(&write("other"));
    assert!(local::peek(k).is_some(), "a write elsewhere leaves it");
    local::apply(&write("orders"));
    assert!(local::peek(k).is_none(), "a write to what it read drops it");
}

/// What a run that read nothing is kept as.
fn kept_empty() -> Result<Kept, Uncacheable> {
    Ok(Kept::new(Duration::from_secs(30), ReadSet::default()))
}

#[test]
fn a_result_is_kept_only_once_its_build_has_settled() {
    let unsettled = Lookup {
        settled: false,
        ..lookup(key())
    };
    let step = Step::Store(local::lead(&unsettled.key), CacheStatus::Miss);
    let stamp = keep_classified(
        &unsettled,
        step,
        &recorded("success", 200, "[1]"),
        kept_empty(),
    );
    assert_eq!(stamp.status, CacheStatus::Miss);
    assert!(
        stamp.deps.is_none() && stamp.max_age.is_none(),
        "nothing tells the browser to hold it"
    );
    assert!(
        local::peek(&unsettled.key).is_none(),
        "a new build's run is not kept"
    );
    let observed = Step::Observe {
        guard: local::lead(&unsettled.key),
        stored: None,
        refresh: false,
    };
    keep_classified(
        &unsettled,
        observed,
        &recorded("success", 200, "[1]"),
        kept_empty(),
    );
    assert!(local::peek(&unsettled.key).is_none(), "nor its etag");

    let settled = lookup(key());
    let step = Step::Store(local::lead(&settled.key), CacheStatus::Miss);
    let stamp = keep_classified(
        &settled,
        step,
        &recorded("success", 200, "[1]"),
        kept_empty(),
    );
    assert_eq!(stamp.status, CacheStatus::Miss);
    assert_eq!(stamp.max_age, Some(30));
    let stored = local::peek(&settled.key).expect("a settled build's run is kept");
    assert_eq!(stored.body.as_ref(), b"[1]");
}

#[tokio::test]
async fn an_unsettled_build_runs_without_leading_its_key() {
    let unsettled = Lookup {
        settled: false,
        ..lookup(key())
    };
    for _ in 0..2 {
        assert!(
            matches!(serve(&unsettled, false, None).await, Ok(Step::Run)),
            "a caller of a new build neither leads nor waits"
        );
    }
    assert!(
        matches!(local::begin(&unsettled.key).await, Flight::Lead(_)),
        "nobody was left leading the key"
    );
    let now = Instant::now();
    let stored = FnCacheEntry {
        body: Bytes::from_static(b"[1]"),
        http_status: 200,
        etag: etag_of(200, b"[1]"),
        read_set: ReadSet::default(),
        stored_at: now,
        expires_at: now + Duration::from_secs(30),
    };
    local::put(local::lead(&unsettled.key), stored);
    let answered = serve(&unsettled, false, None)
        .await
        .err()
        .expect("what is stored still answers");
    assert_eq!(answered.headers()[wire::CACHE_HEADER], "hit");
    let settled = lookup(key());
    assert!(matches!(
        serve(&settled, false, None).await,
        Ok(Step::Store(_, CacheStatus::Miss))
    ));
}

#[test]
fn observe_compares_a_stored_etag_whatever_the_fresh_class() {
    let looked = lookup(key());
    let k = &looked.key;
    let now = Instant::now();
    let stored = Arc::new(FnCacheEntry {
        body: Bytes::new(),
        http_status: 200,
        etag: etag_of(200, b"[1]"),
        read_set: ReadSet::default(),
        stored_at: now,
        expires_at: now + Duration::from_secs(30),
    });
    let observed = |body: &str, refresh: bool| {
        let step = Step::Observe {
            guard: local::lead(k),
            stored: Some(stored.clone()),
            refresh,
        };
        keep(&looked, step, &recorded("success", 200, body)).status
    };
    assert_eq!(observed("[1]", false), CacheStatus::ObserveMatch);
    assert_eq!(observed("[2]", false), CacheStatus::ObserveMismatch);
    assert_eq!(
        observed("[1]", true),
        CacheStatus::Uncacheable(Uncacheable::UnclassifiedOp),
        "a refresh compares nothing"
    );
}

#[test]
fn every_query_mode_answer_says_what_the_plane_did_and_is_never_kept_by_the_browser() {
    let mut response = StatusCode::OK.into_response();
    Stamp {
        status: CacheStatus::Hit,
        etag: Some("\"abc\"".into()),
        deps: Some("0123456789abcdef".into()),
        max_age: Some(12),
    }
    .apply(response.headers_mut());
    let headers = response.headers();
    assert_eq!(headers[wire::CACHE_HEADER], "hit");
    assert_eq!(headers[header::CACHE_CONTROL], wire::CACHE_CONTROL);
    assert_eq!(headers[header::ETAG], "\"abc\"");
    assert_eq!(headers[wire::DEPS_HEADER], "0123456789abcdef");
    assert_eq!(headers[wire::MAX_AGE_HEADER], "12");

    let mut plain = StatusCode::OK.into_response();
    Stamp::only(CacheStatus::Off).apply(plain.headers_mut());
    assert_eq!(plain.headers()[wire::CACHE_HEADER], "off");
    assert!(plain.headers().get(header::ETAG).is_none());
}
