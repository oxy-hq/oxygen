use super::*;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn serve(route: &str, status: u16, body: serde_json::Value) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn an_older_airhouse_answers_404_to_the_index() {
    let server = MockServer::start().await;
    let err = StatsEndpoint::new(server.uri())
        .v1_index()
        .await
        .unwrap_err();
    assert!(is_no_such_route(&err), "{err}");
}

#[tokio::test]
async fn reads_the_envelope_and_ignores_fields_it_does_not_know() {
    let server = serve(
        "/api/v1",
        200,
        serde_json::json!({
            "api": "v1", "generated_at": "2026-12-04T10:00:00Z", "pod": "cp-0",
            "role": "control", "version": "0.1.58",
            "endpoints": ["/api/v1/fleet"], "added_in_a_later_release": {"x": 1}
        }),
    )
    .await;
    let index = StatsEndpoint::new(server.uri()).v1_index().await.unwrap();
    assert_eq!(index.envelope.version.as_deref(), Some("0.1.58"));
    assert_eq!(index.envelope.pod.as_deref(), Some("cp-0"));
    assert_eq!(index.body.endpoints, ["/api/v1/fleet"]);
}

#[tokio::test]
async fn reads_tenants_with_every_nullable_field_null() {
    let server = serve(
        "/api/v1/tenants",
        200,
        serde_json::json!({
            "api": "v1", "sources": {
                "health": {"state": "unavailable", "reason": "pool timed out", "age_secs": null},
                "usage": {"state": "ok", "reason": null, "age_secs": 3}},
            "tenants": [{
                "tenant": "pokehouse", "status": "active", "created_at": "2026-01-01T00:00:00Z",
                "tier": null, "reasons": [], "health_error": null, "usage_error": null,
                "storage": {"bytes": 5, "rows": 9, "live_files": 2, "tables": 1},
                "writes_24h": null, "tables_upserting": null, "last_write_at": null,
                "compaction": null, "maintenance": null }]
        }),
    )
    .await;
    let body = StatsEndpoint::new(server.uri())
        .v1_tenants()
        .await
        .unwrap()
        .body;
    let health = body.sources.health.as_ref().unwrap();
    assert_eq!(health.state, "unavailable");
    assert_eq!(health.reason.as_deref(), Some("pool timed out"));
    let t = &body.tenants[0];
    assert_eq!(t.storage.as_ref().unwrap().bytes, 5);
    assert!(t.tier.is_none() && t.writes_24h.is_none() && t.maintenance.is_none());
}

#[tokio::test]
async fn a_tenant_id_cannot_change_the_path_it_is_put_in() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/tenants/a%2Fb%3Fc"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"api": "v1", "tenant": {"tenant": "a/b?c"}})),
        )
        .mount(&server)
        .await;
    let got = StatsEndpoint::new(server.uri())
        .v1_tenant("a/b?c")
        .await
        .unwrap();
    assert_eq!(got.body.tenant.tenant, "a/b?c");
}

#[tokio::test]
async fn query_filters_go_in_the_query_string() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/queries"))
        .and(query_param("kind", "failed"))
        .and(query_param("tenant", "poke house"))
        .and(query_param("limit", "200"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "api": "v1", "kind": "failed", "slow_threshold_ms": 1000, "queries": [{
                "query_id": "ab12", "tenant": "poke house", "outcome": "error",
                "finished_at": "2026-12-04T10:00:00Z", "elapsed_ms": 40, "fingerprint": "9f2c1a7b",
                "rows": null, "queue_wait_ms": null }]
        })))
        .mount(&server)
        .await;
    let got = StatsEndpoint::new(server.uri())
        .v1_queries(QueryKind::Failed, Some("poke house"), 200)
        .await
        .unwrap();
    assert_eq!(got.body.slow_threshold_ms, Some(1000));
    assert_eq!(got.body.queries[0].rows, None);
}

/// Airhouse spells each order its own way; a wrong word is a 400 or, worse, a
/// silently different default order.
#[tokio::test]
async fn each_statement_order_goes_in_the_query_string_as_airhouse_spells_it() {
    for (order, spelled) in [
        (StatementOrder::TotalTime, "total_time"),
        (StatementOrder::Calls, "calls"),
        (StatementOrder::MaxTime, "max_time"),
        (StatementOrder::Errors, "errors"),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/statements"))
            .and(query_param("order", spelled))
            .and(query_param("tenant", "poke house"))
            .and(query_param("limit", "50"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "api": "v1", "tracked": 3, "statements": []
            })))
            .mount(&server)
            .await;
        let got = StatsEndpoint::new(server.uri())
            .v1_statements(Some("poke house"), order, 50)
            .await
            .unwrap_or_else(|e| panic!("{order:?} as `{spelled}`: {e}"));
        assert_eq!(got.body.tracked, Some(3), "{order:?}");
    }
}

#[test]
fn a_blank_monitoring_token_counts_as_unset_and_a_set_one_is_trimmed() {
    assert_eq!(monitoring_token(None), None);
    assert_eq!(monitoring_token(Some(String::new())), None);
    assert_eq!(monitoring_token(Some("  \n".into())), None);
    assert_eq!(
        monitoring_token(Some(" tok-1 \n".into())),
        Some("tok-1".into())
    );
}

/// The v1 error body names a code, which tells "history is off" from a failure.
#[tokio::test]
async fn a_v1_error_carries_its_code_and_message() {
    let server = serve(
        "/api/v1/fleet/history",
        503,
        serde_json::json!({"error": {"code": "history_disabled", "message": "sampler is off"}}),
    )
    .await;
    let err = StatsEndpoint::new(server.uri())
        .v1_fleet_history(30)
        .await
        .unwrap_err();
    match err {
        StatsError::Status {
            status,
            reason,
            code,
        } => {
            assert_eq!(status, 503);
            assert_eq!(reason, "sampler is off");
            assert_eq!(code.as_deref(), Some("history_disabled"));
        }
        other => panic!("{other}"),
    }
}

#[tokio::test]
async fn reads_a_pod_with_a_series_and_null_percentiles() {
    let server = serve(
        "/api/v1/pod",
        200,
        serde_json::json!({
            "api": "v1", "pod": "airhouse-dp-0", "role": "data", "version": "0.1.58",
            "process": {"started_at": "2026-12-04T09:00:00Z", "uptime_secs": 3600, "ready": true,
                        "draining": false, "circuit_breaker": {"state": "closed", "trips": 0}},
            "queries": {"active": 1, "queued": 0, "max_concurrent": 48, "total": 9},
            "connections": {"active": 3, "max": null},
            "cache": {"hits": 0, "misses": 0, "hit_ratio": null},
            "write_lock": {"held": 1, "waiting": 2, "longest_current_hold_ms": null},
            "window": {"minutes": 5, "queries": 0, "latency_ms": null},
            "series": {"interval_secs": 60, "points": [
                {"t": "2026-12-04T10:00:00Z", "queries": 0, "p95_ms": null, "active_max": 0}]}
        }),
    )
    .await;
    let pod = StatsEndpoint::new(server.uri()).v1_pod().await.unwrap();
    assert_eq!(pod.envelope.pod.as_deref(), Some("airhouse-dp-0"));
    assert_eq!(pod.body.connections.max, None);
    assert_eq!(pod.body.cache.hit_ratio, None);
    assert!(pod.body.window.latency_ms.is_none());
    assert_eq!(pod.body.series.points[0].p95_ms, None);
    assert_eq!(pod.body.write_lock.longest_current_hold_ms, None);
}

#[tokio::test]
async fn a_tenant_body_with_every_list_and_count_null_decodes() {
    let server = serve(
        "/api/v1/tenants/pokehouse",
        200,
        serde_json::json!({
            "api": "v1", "sources": {},
            "tenant": {"tenant": "pokehouse"},
            "schemas": null, "tables": null, "runs": null, "events": null
        }),
    )
    .await;
    let body = StatsEndpoint::new(server.uri())
        .v1_tenant("pokehouse")
        .await
        .unwrap()
        .body;
    assert!(body.schemas.is_none() && body.tables.is_none());
    assert!(body.runs.is_none() && body.events.is_none());
}

#[tokio::test]
async fn a_404_with_the_not_found_code_is_an_unknown_tenant_and_without_it_an_older_airhouse() {
    let named = serve(
        "/api/v1/tenants/nobody",
        404,
        serde_json::json!({"error": {"code": "not_found", "message": "no such tenant"}}),
    )
    .await;
    let err = StatsEndpoint::new(named.uri())
        .v1_tenant("nobody")
        .await
        .unwrap_err();
    assert!(is_unknown_tenant(&err) && !is_no_such_route(&err), "{err}");

    let empty = MockServer::start().await;
    let err = StatsEndpoint::new(empty.uri())
        .v1_tenant("nobody")
        .await
        .unwrap_err();
    assert!(is_no_such_route(&err) && !is_unknown_tenant(&err), "{err}");
}

#[tokio::test]
async fn the_monitoring_token_goes_on_v1_requests_and_on_nothing_else() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/pod"))
        .and(header("authorization", "Bearer monitor-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"api": "v1"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/stats"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let endpoint =
        StatsEndpoint::new(server.uri()).with_monitoring_token(Some("monitor-secret".into()));
    endpoint.v1_pod().await.unwrap();
    endpoint.process_stats().await.unwrap();
    let old_report = &server.received_requests().await.unwrap()[1];
    assert!(old_report.headers.get("authorization").is_none());
}

#[tokio::test]
async fn an_airhouse_that_refuses_the_token_is_a_failed_read_not_an_older_airhouse() {
    let server = serve(
        "/api/v1",
        401,
        serde_json::json!({"error": {"code": "unauthorized", "message": "missing or invalid bearer token"}}),
    )
    .await;
    let err = StatsEndpoint::new(server.uri())
        .with_monitoring_token(None)
        .v1_index()
        .await
        .unwrap_err();
    assert!(!is_no_such_route(&err));
    assert_eq!(
        err.to_string(),
        "Airhouse answered 401: missing or invalid bearer token"
    );
}
