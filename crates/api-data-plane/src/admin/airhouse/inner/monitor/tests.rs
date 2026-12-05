//! The endpoints end to end against stand-ins for the control plane and for
//! pods: everything but the database, whose lookups only name each tenant's
//! workspace (`scope_tests::owners`).

use ::airhouse::stats::StatsEndpoint;
use ::airhouse::stats::data_planes::DataPlanePool;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::common::{Ctx, Scope};
use super::scope_tests::{ACME, owners};
use super::{overview, tenants};

pub(super) fn now() -> DateTime<Utc> {
    DateTime::from_timestamp(1_796_000_060, 0).unwrap()
}

pub(super) fn ctx(cp: &MockServer, pools: Vec<DataPlanePool>) -> Ctx {
    Ctx {
        cp: StatsEndpoint::new(cp.uri()),
        pools,
    }
}

pub(super) fn pool(name: &str, server: &MockServer) -> DataPlanePool {
    DataPlanePool {
        name: name.into(),
        host: server.address().to_string(),
    }
}

pub(super) async fn mount(server: &MockServer, route: &str, status: u16, body: Value) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(server)
        .await;
}

pub(super) fn json_of<T: serde::Serialize>(page: &T) -> Value {
    serde_json::to_value(page).unwrap()
}

pub(super) fn tenant_ids(list: &Value, key: &str) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|row| row[key].as_str().unwrap().to_string())
        .collect()
}

pub(super) fn envelope(role: &str, pod: &str) -> Value {
    json!({"api": "v1", "generated_at": "2026-12-04T10:00:00Z", "pod": pod, "role": role, "version": "0.1.58"})
}

pub(super) fn with_envelope(role: &str, pod: &str, body: Value) -> Value {
    let mut out = envelope(role, pod);
    out.as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    out
}

/// A control plane that serves the whole v1 API for three tenants: one it
/// could not scan, one stalled (pokehouse) and one healthy (acme).
pub(super) async fn control_plane() -> MockServer {
    let cp = MockServer::start().await;
    mount(
        &cp,
        "/api/v1",
        200,
        with_envelope("control", "cp-0", json!({"endpoints": ["/api/v1/fleet"]})),
    )
    .await;
    let ok = |age: Value| json!({"state": "ok", "reason": null, "age_secs": age});
    mount(&cp, "/api/v1/tenants", 200, with_envelope("control", "cp-0", json!({
        "sources": {"health": ok(json!(40)), "usage": ok(json!(3)), "runs": ok(Value::Null), "events": ok(Value::Null), "history": ok(json!(1800))},
        "tenants": [
            {"tenant": "orphan", "status": "active", "tier": null, "reasons": [],
             "health_error": "scan timed out", "usage_error": null, "storage": null,
             "writes_24h": null, "last_write_at": null, "compaction": null, "maintenance": null},
            {"tenant": "pokehouse", "status": "active", "tier": "critical",
             "reasons": ["18700 small files cannot be merged"], "health_error": null, "usage_error": null,
             "storage": {"bytes": 5000, "rows": 9000, "live_files": 32765, "tables": 3},
             "writes_24h": 30700, "last_write_at": "2026-12-04T09:59:00Z",
             "compaction": {"backlog_files": 14000, "backlog_bytes": 99, "small_files": 30000,
                            "unplannable_small_files": 18700, "snapshot_depth": 9000},
             "maintenance": {"last_run_at": "2026-12-03T17:30:00Z", "last_stop_reason": "Drained",
                             "last_duration_ms": 496000, "last_merged_at": null,
                             "runs_without_merge": 3, "runs_seen": 4, "stalled": true}},
            {"tenant": "oxy-ws-acme", "status": "active", "tier": "healthy", "reasons": [],
             "health_error": null, "usage_error": null,
             "storage": {"bytes": 1200, "rows": 14, "live_files": 120, "tables": 1},
             "writes_24h": 12, "last_write_at": null,
             "compaction": {"backlog_files": 0, "backlog_bytes": 0, "small_files": 0,
                            "unplannable_small_files": 0, "snapshot_depth": null},
             "maintenance": {"last_run_at": "2026-12-03T17:30:00Z", "last_stop_reason": "Drained",
                             "last_duration_ms": 1, "last_merged_at": "2026-12-03T17:30:00Z",
                             "runs_without_merge": 0, "runs_seen": 1, "stalled": false}}
        ]
    }))).await;
    mount(&cp, "/api/v1/fleet/history", 200, with_envelope("control", "cp-0", json!({
        "interval_secs": 86400,
        "points": [{"t": "2026-12-04T00:00:00Z", "bytes": 6200, "rows": 9014, "live_files": 32885,
                    "tables": 4, "backlog_files": 14000, "writes_24h": 30712, "tenants": 3}]
    }))).await;
    mount(&cp, "/api/v1/tenants/oxy-ws-acme/history", 200, with_envelope("control", "cp-0", json!({
        "interval_secs": 86400,
        "points": [{"t": "2026-12-04T00:00:00Z", "bytes": 1200, "rows": 14, "live_files": 120,
                    "tables": 1, "backlog_files": 0, "writes_24h": 12}]
    }))).await;
    mount(
        &cp,
        "/api/v1/maintenance/runs",
        200,
        with_envelope(
            "control",
            "cp-0",
            json!({"runs": [
        run("pokehouse", "2026-12-03T17:30:00Z"), run("oxy-ws-acme", "2026-12-03T18:30:00Z")]}),
        ),
    )
    .await;
    mount(
        &cp,
        "/api/v1/maintenance/events",
        200,
        with_envelope(
            "control",
            "cp-0",
            json!({"events": [
        event("pokehouse", 7), event("oxy-ws-acme", 8)]}),
        ),
    )
    .await;
    cp
}

pub(super) fn run(tenant: &str, at: &str) -> Value {
    json!({"tenant": tenant, "started_at": at, "duration_ms": 5, "units_planned": 1, "units_committed": 1,
           "files_eliminated": 0, "stop_reason": "Stalled", "dry_run": false})
}

pub(super) fn event(tenant: &str, table: i64) -> Value {
    json!({"tenant": tenant, "table_id": table, "detail": "schema mismatch", "files": 3,
           "first_seen": "2026-11-20T00:00:00Z", "last_seen": "2026-12-03T17:30:00Z", "seen_count": 52})
}

fn statement(tenant: &str, id: &str, elapsed: u64) -> Value {
    json!({"query_id": id, "tenant": tenant, "user": "svc_app", "workload": "interactive",
           "state": "running", "started_at": "2026-12-04T10:00:00Z", "elapsed_ms": elapsed,
           "state_ms": elapsed, "in_transaction": false, "holds_write_lock": false,
           "op": "SELECT", "statement": "select ?"})
}

fn finished(tenant: &str, id: &str, elapsed: u64, at: &str) -> Value {
    json!({"query_id": id, "tenant": tenant, "outcome": "ok", "finished_at": at,
           "elapsed_ms": elapsed, "fingerprint": "9f2c1a7b", "statement": "select ?"})
}

fn stat_row(tenant: &str, calls: u64, total: u64) -> Value {
    json!({"tenant": tenant, "fingerprint": "9f2c1a7b", "op": "SELECT", "statement": "select ?",
           "calls": calls, "errors": 0, "total_ms": total, "mean_ms": 1, "max_ms": 9, "rows": 4,
           "first_seen": "2026-12-04T09:00:00Z", "last_seen": "2026-12-04T10:00:00Z"})
}

/// A data-plane pod with a write lock held for four minutes by pokehouse, 12
/// of 100 queries failing, and 48 of 50 connections in use.
pub(super) async fn data_plane(name: &str) -> MockServer {
    let s = MockServer::start().await;
    mount(&s, "/api/v1/pod", 200, with_envelope("data", name, json!({
        "process": {"started_at": "2026-12-04T09:00:00Z", "uptime_secs": 3600, "ready": true,
                    "draining": false, "circuit_breaker": {"state": "closed", "trips": 0}},
        "queries": {"active": 2, "queued": 0, "max_concurrent": 48},
        "connections": {"active": 48, "max": 50},
        "write_lock": {"held": 1, "waiting": 2, "waits_over_60s": 131},
        "window": {"minutes": 5, "queries": 100, "failed": 10, "timed_out": 2,
                   "latency_ms": {"p50": 5, "p95": 250, "p99": 900}},
        "series": {"interval_secs": 60, "points": [
            {"t": "2026-12-04T10:00:00Z", "queries": 50, "failed": 5, "active_max": 2, "queued_max": 0},
            {"t": "2026-12-04T10:01:00Z", "queries": 50, "failed": 5, "active_max": 1, "queued_max": 0}]}
    }))).await;
    mount(&s, "/api/v1/activity", 200, with_envelope("data", name, json!({
        "statements": [statement("pokehouse", "a1", 5000), statement("oxy-ws-acme", "b1", 9000)],
        "write_locks": [
            {"tenant": "pokehouse", "held_ms": 250000, "waiting": 2, "longest_wait_ms": 66000,
             "holder": {"query_id": null, "user": "svc_app", "in_transaction": true, "idle": true}},
            {"tenant": "oxy-ws-acme", "held_ms": 90000, "waiting": 0, "longest_wait_ms": null,
             "holder": {"query_id": "b1", "user": "app", "in_transaction": false, "idle": false}}],
        "truncated": false
    }))).await;
    for (kind, body) in [
        (
            "slow",
            json!([
                finished("pokehouse", "s1", 4000, "2026-12-04T10:00:00Z"),
                finished("oxy-ws-acme", "s2", 9000, "2026-12-04T10:00:01Z")
            ]),
        ),
        (
            "failed",
            json!([
                finished("pokehouse", "f1", 10, "2026-12-04T10:00:02Z"),
                finished("oxy-ws-acme", "f2", 10, "2026-12-04T10:00:03Z")
            ]),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path("/api/v1/queries"))
            .and(query_param("kind", kind))
            .respond_with(ResponseTemplate::new(200).set_body_json(with_envelope(
                "data",
                name,
                json!({"kind": kind, "slow_threshold_ms": 1000, "queries": body}),
            )))
            .mount(&s)
            .await;
    }
    mount(
        &s,
        "/api/v1/statements",
        200,
        with_envelope(
            "data",
            name,
            json!({
                "since": "2026-12-04T09:00:00Z", "tracked": 2, "evicted": 0,
                "statements": [stat_row("pokehouse", 10, 100), stat_row("oxy-ws-acme", 1, 7)]
            }),
        ),
    )
    .await;
    mount(&s, "/api/v1/pod/tenants", 200, with_envelope("data", name, json!({"tenants": [
        {"tenant": "pokehouse", "last_hour": {"queries": 957, "failed": 4, "timed_out": 0, "rejected": 1,
                                              "latency_ms": {"p50": 1, "p95": 400, "p99": 9}},
         "active_queries": 1, "sessions": 3, "write_lock": {"held_ms": 250000, "waiting": 2,
                                                             "waits": 9, "waits_over_60s": 4, "max_wait_ms": 66000}},
        {"tenant": "oxy-ws-acme", "last_hour": {"queries": 24}}]}))).await;
    s
}

pub(super) fn kinds(page: &Value) -> Vec<String> {
    tenant_ids(&page["findings"], "kind")
}

#[tokio::test]
async fn the_overview_totals_the_fleet_merges_the_pods_and_lists_what_is_wrong() {
    let (cp, dp, down) = (
        control_plane().await,
        data_plane("dp-0").await,
        MockServer::start().await,
    );
    let owners = owners();
    let scope = Scope::new(&owners, None);
    let pools = vec![
        pool("serving", &dp),
        DataPlanePool {
            name: "analytics".into(),
            host: "127.0.0.1:1".into(),
        },
    ];
    drop(down);
    let overview::Read::V1(r) = overview::read(&ctx(&cp, pools), &scope).await else {
        panic!("a v1 Airhouse");
    };
    let page = json_of(&overview::assemble(&r, &scope, now()));

    assert_eq!(
        (page["api"].as_str(), page["version"].as_str()),
        (Some("v1"), Some("0.1.58"))
    );
    assert_eq!(page["configured"], true);
    // Airhouse can serve an earlier report while it scans again: its age comes
    // through, so the page can say the tiers and the backlog are old.
    assert_eq!(
        page["sources"]["health"],
        json!({"state": "ok", "reason": null, "age_secs": 40})
    );
    assert!(
        page["sources"]["fleet"].get("age_secs").is_none(),
        "only the health source carries an age"
    );
    let fleet = &page["fleet"];
    assert_eq!(
        (fleet["tenants"].as_u64(), fleet["unreadable"].as_u64()),
        (Some(3), Some(1))
    );
    assert_eq!(fleet["tier"], "critical");
    assert_eq!(
        (fleet["bytes"].as_i64(), fleet["writes_24h"].as_i64()),
        (Some(6200), Some(30712))
    );
    assert_eq!(
        (
            fleet["backlog_files"].as_i64(),
            fleet["stalled_tenants"].as_u64()
        ),
        (Some(14000), Some(1))
    );
    assert_eq!(fleet["unmergeable_file_sets"], 2);
    let traffic = &page["traffic"];
    assert_eq!(
        (
            traffic["pods"].as_u64(),
            traffic["pods_unreachable"].as_u64()
        ),
        (Some(2), Some(1))
    );
    assert_eq!(traffic["queries_per_min"], 20.0);
    assert_eq!(traffic["p95_ms"], 250);
    assert_eq!(page["series"]["points"].as_array().unwrap().len(), 2);
    assert_eq!(page["history"]["points"][0]["tenants"], 3);
    for source in ["fleet", "pods", "history"] {
        assert_eq!(page["sources"][source]["state"], "ok", "{source}");
    }
    // The lock on acme was held 90 s: over a minute, no waiter, so it warns.
    assert_eq!(
        kinds(&page),
        [
            "tenant_unreadable",
            "compaction_stalled",
            "write_lock_held",
            "pod_unreachable",
            "error_rate_high",
            "write_lock_held",
            "connections_near_limit"
        ]
    );
    let severities = tenant_ids(&page["findings"], "severity");
    assert_eq!(
        severities,
        [
            "danger", "danger", "danger", "danger", "danger", "warn", "warn"
        ]
    );
}

/// The caller's orgs only: their tenant, totals over it, history summed over
/// their tenants, and nothing about pokehouse in any finding.
#[tokio::test]
async fn a_bounded_overview_covers_only_the_callers_tenants() {
    let (cp, dp) = (control_plane().await, data_plane("dp-0").await);
    let owners = owners();
    let orgs = [ACME];
    let scope = Scope::new(&owners, Some(&orgs));
    let overview::Read::V1(r) = overview::read(&ctx(&cp, vec![pool("serving", &dp)]), &scope).await
    else {
        panic!("a v1 Airhouse");
    };
    let page = json_of(&overview::assemble(&r, &scope, now()));

    let fleet = &page["fleet"];
    assert_eq!(
        (fleet["tenants"].as_u64(), fleet["unreadable"].as_u64()),
        (Some(1), Some(0))
    );
    assert_eq!(
        (fleet["bytes"].as_i64(), fleet["tier"].as_str()),
        (Some(1200), Some("healthy"))
    );
    assert_eq!(
        (
            fleet["stalled_tenants"].as_u64(),
            fleet["unmergeable_file_sets"].as_u64()
        ),
        (Some(0), Some(1))
    );
    assert_eq!(
        page["history"]["points"][0]["bytes"], 1200,
        "their tenants' series, not the fleet's"
    );
    assert_eq!(page["history"]["points"][0]["tenants"], 1);
    let text = page["findings"].to_string();
    assert!(
        !text.contains("pokehouse") && !text.contains("orphan"),
        "{text}"
    );
    assert!(
        kinds(&page).contains(&"write_lock_held".to_string()),
        "their own lock is theirs to see"
    );
}

#[tokio::test]
async fn a_bounded_history_over_too_many_tenants_is_unavailable_and_says_why() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    let many: Vec<Value> = (0..26)
        .map(|i| json!({"tenant": format!("t{i}")}))
        .collect();
    mount(
        &cp,
        "/api/v1/tenants",
        200,
        with_envelope("control", "cp-0", json!({"tenants": many})),
    )
    .await;
    mount(
        &cp,
        "/api/v1/maintenance/events",
        200,
        with_envelope("control", "cp-0", json!({"events": []})),
    )
    .await;
    let owners = (0..26)
        .map(|i| (format!("t{i}"), owners()["oxy-ws-acme"].clone()))
        .collect();
    let orgs = [ACME];
    let scope = Scope::new(&owners, Some(&orgs));
    let overview::Read::V1(r) = overview::read(&ctx(&cp, vec![]), &scope).await else {
        panic!("a v1 Airhouse");
    };
    let page = json_of(&overview::assemble(&r, &scope, now()));
    assert!(page["history"].is_null());
    assert_eq!(page["sources"]["history"]["state"], "unavailable");
    assert_eq!(
        page["sources"]["history"]["reason"],
        "too many tenants to sum"
    );
    assert_eq!(page["sources"]["pods"]["state"], "not_configured");
    assert!(
        page["traffic"].is_null() && page["series"].is_null(),
        "no pods, nothing measured"
    );
}

#[tokio::test]
async fn an_airhouse_without_the_monitoring_api_answers_legacy_and_runs_no_old_report() {
    // Only `/api/v1` is mounted (as a 404 by default): a read of any of the old
    // reports would fail the `expect(0)` below.
    let cp = MockServer::start().await;
    for old in ["/api/stats", "/api/maintenance", "/api/usage"] {
        Mock::given(method("GET"))
            .and(path(old))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .expect(0)
            .mount(&cp)
            .await;
    }
    let owners = owners();
    let ctx = ctx(&cp, vec![]);
    let scope = Scope::new(&owners, None);
    assert!(matches!(
        overview::read(&ctx, &scope).await,
        overview::Read::Legacy
    ));
    let page = json_of(&overview::legacy(now()));

    assert_eq!(
        (page["configured"].clone(), page["api"].as_str()),
        (json!(true), Some("legacy"))
    );
    for field in ["traffic", "series", "history"] {
        assert!(page[field].is_null(), "{field}");
    }
    for source in ["fleet", "pods", "history"] {
        assert_eq!(page["sources"][source]["state"], "unsupported", "{source}");
    }
    assert!(page["fleet"]["bytes"].is_null());
    assert!(page["findings"].as_array().unwrap().is_empty());
    // The other endpoints on the same Airhouse: empty lists, sources unsupported.
    let list = tenants::assemble(&tenants::read(&ctx).await, &scope, now());
    let list = json_of(&list);
    assert_eq!(list["api"], "legacy");
    assert!(list["tenants"].as_array().unwrap().is_empty());
    assert_eq!(list["sources"]["fleet"]["state"], "unsupported");
}

#[tokio::test]
async fn the_quick_part_reads_the_pods_and_asks_the_control_plane_for_no_report() {
    // The control plane answers only its index: a read of any report would
    // fail the `expect(0)` below.
    let cp = MockServer::start().await;
    mount(
        &cp,
        "/api/v1",
        200,
        with_envelope("control", "cp-0", json!({"endpoints": ["/api/v1/fleet"]})),
    )
    .await;
    for report in [
        "/api/v1/tenants",
        "/api/v1/fleet/history",
        "/api/v1/maintenance/events",
    ] {
        Mock::given(method("GET"))
            .and(path(report))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .expect(0)
            .mount(&cp)
            .await;
    }
    let dp = data_plane("dp-0").await;
    let owners = owners();
    let scope = Scope::new(&owners, None);
    let r = overview::read_pods_part(&ctx(&cp, vec![pool("serving", &dp)]))
        .await
        .expect("a v1 Airhouse");
    let page = json_of(&overview::assemble_pods_part(&r, &scope, now()));

    assert_eq!(
        (page["configured"].clone(), page["api"].as_str()),
        (json!(true), Some("v1"))
    );
    assert_eq!(page["sources"]["pods"]["state"], "ok");
    for source in ["fleet", "history", "health"] {
        assert_eq!(page["sources"][source]["state"], "pending", "{source}");
    }
    assert!(
        page["traffic"].is_object() && page["series"].is_object(),
        "the pods' numbers are in the quick part"
    );
    assert!(
        page["fleet"]["bytes"].is_null() && page["history"].is_null(),
        "nothing the control plane reports is a number here"
    );
    let unread: Vec<&Value> = page["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .filter(|f| f["kind"] == "source_unavailable")
        .collect();
    assert!(
        unread.is_empty(),
        "not asked is not a failed read: {unread:?}"
    );
}

#[tokio::test]
async fn the_quick_part_of_an_airhouse_without_the_monitoring_api_is_none() {
    // `/api/v1` answers 404 by default.
    let cp = MockServer::start().await;
    assert!(overview::read_pods_part(&ctx(&cp, vec![])).await.is_none());
}

#[tokio::test]
async fn a_control_plane_that_does_not_answer_is_api_null_and_unavailable() {
    let owners = owners();
    let scope = Scope::new(&owners, None);
    let down = Ctx {
        cp: StatsEndpoint::new("http://127.0.0.1:1"),
        pools: vec![],
    };
    let overview::Read::V1(r) = overview::read(&down, &scope).await else {
        panic!("not legacy: it did not answer");
    };
    let page = json_of(&overview::assemble(&r, &scope, now()));
    assert!(page["api"].is_null());
    assert_eq!(page["sources"]["fleet"]["state"], "unavailable");
    assert_eq!(page["sources"]["history"]["state"], "unavailable");
    assert!(page["fleet"]["bytes"].is_null() && page["fleet"]["tier"].is_null());
    assert_eq!(kinds(&page), ["source_unavailable", "source_unavailable"]);
}

#[test]
fn a_deployment_without_airhouse_is_not_configured_everywhere() {
    let page = json_of(&overview::not_configured(now()));
    assert_eq!(
        (page["configured"].clone(), page["api"].clone()),
        (json!(false), Value::Null)
    );
    for source in ["fleet", "pods", "history"] {
        assert_eq!(page["sources"][source]["state"], "not_configured");
    }
    // Null is present, not absent: the page tells the two apart.
    assert!(page.as_object().unwrap().contains_key("traffic"));
    assert!(page["fleet"].as_object().unwrap().contains_key("bytes"));
    assert!(page["findings"].as_array().unwrap().is_empty());
}
