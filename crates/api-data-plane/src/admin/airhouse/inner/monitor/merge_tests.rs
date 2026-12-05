//! The merge rules, over plain values.

use ::airhouse::stats::v1::{HistoryBody, PodBody, PodTenant, Series, StatementStat};
use serde_json::json;

use super::common::{PodOutcome, PodsRead, PoolOutcome, Reading};
use super::history::sum_histories;
use super::merge::{merge_pod_tenants, merge_series, merge_statements, traffic};

fn pod(v: serde_json::Value) -> PodBody {
    serde_json::from_value(v).unwrap()
}

fn series(points: serde_json::Value) -> Series {
    serde_json::from_value(json!({"interval_secs": 60, "points": points})).unwrap()
}

fn point(
    t: &str,
    queries: u64,
    p95: Option<u64>,
    active: u64,
    wait: Option<u64>,
) -> serde_json::Value {
    json!({"t": t, "queries": queries, "failed": 1, "timed_out": 0, "rejected": 0,
           "p50_ms": p95.map(|p| p / 2), "p95_ms": p95, "active_max": active,
           "write_lock_wait_max_ms": wait})
}

/// Pod A has minutes 10:00 and 10:01, pod B 10:01 and 10:02. The shared
/// minute is summed, and a minute only one pod has is that pod's alone.
#[test]
fn series_line_up_by_minute_when_pods_only_partly_overlap() {
    let a = series(json!([
        point("2026-12-04T10:00:00Z", 5, Some(100), 1, None),
        point("2026-12-04T10:01:00Z", 7, Some(300), 2, Some(40)),
    ]));
    let b = series(json!([
        point("2026-12-04T10:01:00.250Z", 3, Some(900), 4, Some(10)),
        point("2026-12-04T10:02:00Z", 2, None, 0, None),
    ]));
    let merged = merge_series(&[&a, &b]);
    let ts: Vec<&str> = merged.iter().map(|p| p.t.as_str()).collect();
    assert_eq!(
        ts,
        [
            "2026-12-04T10:00:00Z",
            "2026-12-04T10:01:00Z",
            "2026-12-04T10:02:00Z"
        ]
    );
    assert_eq!(merged[0].queries, 5);
    let shared = &merged[1];
    assert_eq!(shared.queries, 10, "counts add");
    assert_eq!(shared.failed, 2);
    assert_eq!(
        shared.p95_ms,
        Some(900),
        "the worst pod's percentile, not a sum"
    );
    assert_eq!(shared.p50_ms, Some(450));
    assert_eq!(shared.active_max, 6, "concurrent work adds");
    assert_eq!(
        shared.write_lock_wait_max_ms,
        Some(40),
        "a wait takes the longest"
    );
    assert_eq!(
        merged[2].p95_ms, None,
        "no pod had a percentile that minute"
    );
    assert_eq!(merged[2].write_lock_wait_max_ms, None);
}

fn busy(queries: u64, failed: u64, p95: u64, max_conn: serde_json::Value) -> PodBody {
    pod(json!({
        "queries": {"active": 2, "queued": 1, "max_concurrent": 48},
        "connections": {"active": 10, "max": max_conn},
        "write_lock": {"held": 1, "waiting": 2, "waits_over_60s": 5},
        "window": {"minutes": 5, "queries": queries, "failed": failed, "timed_out": 1,
                   "latency_ms": {"p50": 5, "p95": p95, "p99": 900}}
    }))
}

#[test]
fn traffic_adds_counts_and_takes_the_worst_percentile() {
    let (a, b) = (busy(100, 3, 250, json!(50)), busy(50, 0, 800, json!(50)));
    let t = traffic(&[&a, &b], 2, 0).unwrap();
    assert_eq!(t.queries_per_min, Some(30.0), "150 queries over 5 minutes");
    assert_eq!(
        t.failed_ratio,
        Some(5.0 / 150.0),
        "(failed + timed out) / queries"
    );
    assert_eq!(t.p95_ms, Some(800));
    assert_eq!((t.queries_active, t.queries_queued), (4, 2));
    assert_eq!((t.connections_active, t.connections_max), (20, Some(100)));
    assert_eq!(t.max_concurrent, Some(96));
    assert_eq!((t.write_locks_held, t.writes_waiting), (2, 4));
    assert_eq!(t.long_lock_waits, Some(10));
}

#[test]
fn a_limit_one_pod_lacks_is_not_a_limit_for_the_group() {
    let (a, b) = (busy(10, 0, 5, json!(50)), busy(10, 0, 5, json!(null)));
    assert_eq!(traffic(&[&a, &b], 2, 0).unwrap().connections_max, None);
}

#[test]
fn a_window_without_queries_has_no_error_ratio_and_no_percentile() {
    let idle = pod(json!({"window": {"minutes": 5, "queries": 0, "latency_ms": null}}));
    let t = traffic(&[&idle], 1, 0).unwrap();
    assert_eq!((t.failed_ratio, t.p95_ms), (None, None));
    assert_eq!(t.queries_per_min, Some(0.0), "measured, and zero");
    assert_eq!(t.long_lock_waits, None, "the pod did not say");
}

#[test]
fn no_answering_pod_means_no_traffic_rather_than_zero() {
    assert!(traffic(&[], 2, 2).is_none());
}

fn outcome(address: &str, r: Reading<PodBody>) -> PodOutcome<PodBody> {
    PodOutcome {
        address: address.into(),
        reading: r,
    }
}

fn one_pool(pods: Vec<PodOutcome<PodBody>>, error: Option<&str>) -> PodsRead<PodBody> {
    PodsRead {
        pools: vec![PoolOutcome {
            name: "serving".into(),
            host: "h".into(),
            error: error.map(str::to_string),
            pods,
        }],
    }
}

/// One pod down: the answer is the other pod's, and the count says so.
#[test]
fn one_unreachable_pod_is_counted_and_leaves_the_others_numbers_alone() {
    let pods = one_pool(
        vec![
            outcome("10.0.0.1:8080", Reading::Ok(busy(100, 3, 250, json!(50)))),
            outcome("10.0.0.2:8080", Reading::Failed("no answer".into())),
            outcome("10.0.0.3:8080", Reading::Older),
        ],
        None,
    );
    assert_eq!(
        pods.unreachable(),
        1,
        "an older build answered, so it is not unreachable"
    );
    assert_eq!(pods.source().state, "ok");
    let bodies: Vec<&PodBody> = pods.answered().map(|(_, b)| b).collect();
    let t = traffic(&bodies, pods.all().count(), pods.unreachable()).unwrap();
    assert_eq!((t.pods, t.pods_unreachable), (3, 1));
    assert_eq!(t.p95_ms, Some(250));
}

#[test]
fn the_pods_source_names_why_nothing_answered() {
    assert_eq!(PodsRead::<PodBody>::none().source().state, "not_configured");
    let failed = one_pool(vec![outcome("a:1", Reading::Failed("x".into()))], None);
    assert_eq!(failed.source().state, "unavailable");
    let older = one_pool(vec![outcome("a:1", Reading::Older)], None);
    assert_eq!(older.source().state, "unsupported");
    let source = one_pool(vec![], Some("could not resolve h")).source();
    assert_eq!(source.state, "unavailable");
    assert_eq!(source.reason.as_deref(), Some("could not resolve h"));
}

fn stat(
    tenant: &str,
    fp: &str,
    calls: u64,
    (total, max): (f64, f64),
    (first, last): (&str, &str),
) -> StatementStat {
    StatementStat {
        tenant: tenant.into(),
        fingerprint: fp.into(),
        statement: Some("select ?".into()),
        calls,
        errors: 1,
        total_ms: total,
        max_ms: max,
        rows: 10,
        first_seen: first.into(),
        last_seen: last.into(),
        ..StatementStat::default()
    }
}

#[test]
fn statements_merge_by_tenant_and_fingerprint() {
    let rows = vec![
        stat(
            "pokehouse",
            "aa",
            10,
            (1000.0, 400.0),
            ("2026-12-04T09:00:00Z", "2026-12-04T09:30:00Z"),
        ),
        stat(
            "pokehouse",
            "aa",
            30,
            (3000.0, 900.0),
            ("2026-12-04T08:00:00Z", "2026-12-04T09:10:00Z"),
        ),
        stat(
            "acme",
            "aa",
            1,
            (5.0, 5.0),
            ("2026-12-04T09:00:00Z", "2026-12-04T09:00:00Z"),
        ),
        stat(
            "pokehouse",
            "bb",
            1,
            (9000.0, 9000.0),
            ("2026-12-04T09:00:00Z", "2026-12-04T09:00:00Z"),
        ),
    ];
    let merged = merge_statements(rows, 10);
    let keys: Vec<(&str, &str)> = merged
        .iter()
        .map(|r| (r.tenant.as_str(), r.fingerprint.as_str()))
        .collect();
    assert_eq!(
        keys,
        [("pokehouse", "bb"), ("pokehouse", "aa"), ("acme", "aa")]
    );
    let aa = &merged[1];
    assert_eq!((aa.calls, aa.errors, aa.rows), (40, 2, 20));
    assert_eq!((aa.total_ms, aa.max_ms, aa.mean_ms), (4000.0, 900.0, 100.0));
    assert_eq!(aa.first_seen, "2026-12-04T08:00:00Z");
    assert_eq!(aa.last_seen, "2026-12-04T09:30:00Z");
    let none = merge_statements(vec![stat("a", "x", 0, (0.0, 0.0), ("", ""))], 1);
    assert_eq!(none[0].mean_ms, 0.0, "no calls, no division");
}

#[test]
fn statements_are_cut_to_the_limit_after_merging() {
    let rows = (0..5)
        .map(|i| stat("t", &format!("f{i}"), 1, (i as f64, 0.0), ("", "")))
        .collect();
    let merged = merge_statements(rows, 2);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].fingerprint, "f4");
}

fn pod_tenant(v: serde_json::Value) -> PodTenant {
    serde_json::from_value(v).unwrap()
}

#[test]
fn a_tenants_traffic_adds_over_pods_and_takes_the_highest_wait() {
    let a = vec![pod_tenant(json!({
        "tenant": "pokehouse", "active_queries": 1, "sessions": 4,
        "last_hour": {"queries": 100, "failed": 2, "timed_out": 1, "rejected": 0,
                      "latency_ms": {"p50": 1, "p95": 300, "p99": 9}},
        "write_lock": {"held_ms": 1000, "waiting": 1, "waits_over_60s": 2}}))];
    let b = vec![
        pod_tenant(json!({
            "tenant": "pokehouse", "active_queries": 2, "sessions": null,
            "last_hour": {"queries": 50, "failed": 0, "timed_out": 0, "rejected": 3, "latency_ms": null},
            "write_lock": {"held_ms": 70000, "waiting": 2, "waits_over_60s": 1}})),
        pod_tenant(json!({"tenant": "acme", "last_hour": {"queries": 1}})),
    ];
    let merged = merge_pod_tenants(&[&a, &b]);
    let p = &merged["pokehouse"];
    assert_eq!(
        (p.queries_1h, p.failed_1h, p.timed_out_1h, p.rejected_1h),
        (150, 2, 1, 3)
    );
    assert_eq!(p.p95_ms, Some(300));
    assert_eq!((p.active_queries, p.sessions), (3, Some(4)));
    assert_eq!(p.write_lock_held_ms, Some(70000));
    assert_eq!((p.writes_waiting, p.long_lock_waits), (3, 3));
    assert_eq!(merged["acme"].sessions, None);
    assert!(
        !merged.contains_key("nobody"),
        "a tenant no pod served is absent"
    );
}

#[test]
fn tenant_histories_add_up_point_by_point() {
    let body = |v| serde_json::from_value::<HistoryBody>(v).unwrap();
    let a = body(json!({"interval_secs": 86400, "points": [
        {"t": "2026-12-03T00:00:00Z", "bytes": 10, "rows": 1, "live_files": 2, "backlog_files": 5},
        {"t": "2026-12-04T00:00:00Z", "bytes": 20, "rows": 2, "live_files": 4, "backlog_files": null}]}));
    let b = body(json!({"interval_secs": 86400, "points": [
        {"t": "2026-12-04T00:00:00Z", "bytes": 1, "rows": 1, "live_files": 1, "backlog_files": 3}]}));
    let sum = sum_histories(&[&a, &b]);
    assert_eq!(sum.interval_secs, 86400);
    assert_eq!(sum.points.len(), 2);
    assert_eq!((sum.points[0].bytes, sum.points[0].tenants), (10, 1));
    assert_eq!((sum.points[1].bytes, sum.points[1].tenants), (21, 2));
    assert_eq!(
        sum.points[1].backlog_files,
        Some(3),
        "only one tenant knew it"
    );
}
