//! The stats read end to end against a stand-in Airhouse: everything but the
//! database, whose three lookups only name each tenant's workspace.

use std::collections::HashMap;

use ::airhouse::stats::data_planes::DataPlanePool;
use chrono::{DateTime, Utc};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::{AirhouseStats, Owner, assemble, collect};

const ACME: Uuid = Uuid::from_u128(0xA);
const POKE: Uuid = Uuid::from_u128(0xB);

fn now() -> DateTime<Utc> {
    DateTime::from_timestamp(1_796_000_060, 0).unwrap()
}

fn owners() -> HashMap<String, Owner> {
    let owner = |ws: u128, name: &str, org: Uuid, org_name: &str| Owner {
        workspace_id: Uuid::from_u128(ws),
        workspace_name: name.into(),
        org_id: Some(org),
        org_name: Some(org_name.into()),
    };
    HashMap::from([
        (
            "pokehouse".to_string(),
            owner(1, "prod", POKE, "Poke House"),
        ),
        ("oxy-ws-acme".to_string(), owner(2, "default", ACME, "Acme")),
    ])
}

async fn mount(server: &MockServer, route: &str, status: u16, body: serde_json::Value) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(server)
        .await;
}

/// 2026-12-03, as a control plane would have answered it.
async fn control_plane() -> MockServer {
    let server = MockServer::start().await;
    mount(
        &server,
        "/api/stats",
        200,
        serde_json::json!({ "version": "0.1.57", "role": "control", "serves_queries": false }),
    )
    .await;
    mount(
        &server,
        "/api/maintenance",
        200,
        serde_json::json!({
            "generated_at_unix": 1_796_000_000u64, "tenants_total": 3, "tenants_failed": 1,
            "tier": "critical", "totals_partial": true,
            "tenants": [
                { "tenant": "orphan", "error": "scan timed out after 10s" },
                { "tenant": "pokehouse", "health": {
                    "live_files": 32765, "small_files": 30000, "backlog_files": 14000,
                    "unplannable_small_files": 18700, "snapshot_depth": 9000,
                    "reasons": ["18700 small files cannot be merged"], "tier": "critical",
                    "tables": [
                        { "table_id": 2, "tier": "critical",
                          "reasons": ["100% of files are below target size"] },
                        { "table_id": 5, "tier": "critical",
                          "reasons": ["100% of files are below target size"] },
                        { "table_id": 9, "tier": "healthy", "reasons": [] } ] } },
                { "tenant": "oxy-ws-acme", "health": {
                    "live_files": 120, "backlog_files": 0, "tier": "healthy" } }
            ]
        }),
    )
    .await;
    mount(
        &server,
        "/api/usage",
        200,
        serde_json::json!({ "available": true, "tenants": [
            { "tenant": "orphan", "error": "connect: timed out" },
            { "tenant": "pokehouse", "tables_total": 3, "live_files": 32765, "rows": 9000,
              "bytes": 5000, "writes_24h": 30700, "tables_upserting": 1, "tables": [
                { "table_name": "events", "schema_name": "cameras", "live_files": 20000,
                  "rows": 5000, "bytes": 1000, "snapshots_24h": 22000, "last_write_unix": 1_796_000_000 },
                { "table_name": "orders", "schema_name": "toast_pos", "live_files": 12000,
                  "rows": 3000, "bytes": 3500, "snapshots_24h": 8600, "delete_files": 40,
                  "last_write_unix": 1_795_990_000 },
                { "table_name": "posted", "schema_name": "app_bookkeeping", "live_files": 765,
                  "rows": 1000, "bytes": 500, "snapshots_24h": 100 } ] },
            { "tenant": "oxy-ws-acme", "tables_total": 1, "live_files": 120, "rows": 14,
              "bytes": 1200, "writes_24h": 12, "tables": [
                { "table_name": "orders", "schema_name": "main", "live_files": 120, "rows": 14,
                  "bytes": 1200, "snapshots_24h": 12 } ] }
        ]}),
    )
    .await;
    let run = |tenant: &str, at: &str, merged: i64, stop: &str| {
        serde_json::json!({ "tenant": tenant, "started_at": at, "duration_ms": 496000,
            "files_eliminated": merged, "stop_reason": stop, "dry_run": false })
    };
    mount(
        &server,
        "/api/maintenance/history",
        200,
        serde_json::json!({ "available": true, "runs": [
            run("pokehouse", "2026-12-03T17:30:00Z", 0, "Stalled"),
            run("oxy-ws-acme", "2026-12-03T17:30:00Z", 4, "Drained"),
            run("pokehouse", "2026-12-03T11:30:00Z", 0, "Stalled"),
            run("pokehouse", "2026-11-29T23:30:00Z", 2500, "Drained"),
        ]}),
    )
    .await;
    mount(
        &server,
        "/api/compaction/events",
        200,
        serde_json::json!({ "events": [
            { "tenant": "pokehouse", "table_id": 7, "detail": "schema mismatch",
              "file_ids": [1, 2, 3], "first_seen": "2026-11-20T00:00:00Z",
              "last_seen": "2026-12-03T17:30:00Z", "seen_count": 52 } ] }),
    )
    .await;
    server
}

async fn data_plane() -> MockServer {
    let server = MockServer::start().await;
    mount(
        &server,
        "/api/stats",
        200,
        serde_json::json!({
            "version": "0.1.57", "uptime_secs": 86400, "queries_active": 3, "queries_total": 981,
            "queries_failed": 2, "queries_rejected": 0, "connections_active": 48,
            "connections_rejected": 25, "cache_hit_ratio": 0.64,
            "circuit_breaker_state": "Closed", "max_concurrent_queries": 48
        }),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/metrics"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "airhouse_connections_queued 0\n\
             airhouse_pool_instances_resident 3\n\
             airhouse_pool_max_instances 3\n\
             airhouse_tenant_queries_total{tenant_id=\"pokehouse\"} 957\n\
             airhouse_tenant_queries_total{tenant_id=\"oxy-ws-acme\"} 24\n\
             airhouse_tenant_queries_rejected_total{tenant_id=\"pokehouse\"} 4\n\
             airhouse_write_gate_wait_seconds_bucket{le=\"60\"} 9000\n\
             airhouse_write_gate_wait_seconds_count 9131\n",
        ))
        .mount(&server)
        .await;
    server
}

async fn read(cp: &MockServer, pools: Vec<DataPlanePool>, scope: Option<&[Uuid]>) -> AirhouseStats {
    let readings = collect::read(&cp.uri(), pools).await;
    assemble::assemble(readings, &owners(), scope, now())
}

fn pool(server: &MockServer) -> Vec<DataPlanePool> {
    vec![DataPlanePool {
        name: "analytics".into(),
        host: server.address().to_string(),
    }]
}

#[tokio::test]
async fn a_whole_read_names_each_tenant_and_puts_the_worst_first() {
    let (cp, dp) = (control_plane().await, data_plane().await);
    let stats = read(&cp, pool(&dp), None).await;

    assert!(stats.configured);
    assert_eq!(stats.version.as_deref(), Some("0.1.57"));
    for source in [
        &stats.sources.health,
        &stats.sources.usage,
        &stats.sources.runs,
        &stats.sources.events,
        &stats.sources.data_planes,
    ] {
        assert_eq!(source.state, "ok", "{source:?}");
    }

    // Unread first, then the tenant whose compaction stopped, then the healthy one.
    let order: Vec<&str> = stats.tenants.iter().map(|t| t.tenant_id.as_str()).collect();
    assert_eq!(order, ["orphan", "pokehouse", "oxy-ws-acme"]);

    let orphan = &stats.tenants[0];
    assert_eq!(orphan.workspace_name, None, "Oxy has no row for it");
    assert_eq!(
        orphan.health_error.as_deref(),
        Some("scan timed out after 10s")
    );
    assert!(orphan.health.is_none() && orphan.usage.is_none());

    let poke = &stats.tenants[1];
    assert_eq!(poke.org_name.as_deref(), Some("Poke House"));
    assert_eq!(poke.workspace_name.as_deref(), Some("prod"));
    // Airhouse states most reasons per table; the tenant shows each once.
    assert_eq!(
        poke.health.as_ref().unwrap().reasons,
        [
            "18700 small files cannot be merged",
            "100% of files are below target size (2 tables)"
        ]
    );
    let compaction = poke.compaction.as_ref().unwrap();
    assert!(compaction.stalled);
    assert_eq!(compaction.runs_without_merge, 2);
    assert_eq!(
        compaction.last_merged_at.as_deref(),
        Some("2026-11-29T23:30:00Z")
    );
    let queries = poke.queries.as_ref().unwrap();
    assert_eq!((queries.total, queries.rejected), (957, 4));

    // Who writes: the schemas, busiest first.
    let usage = poke.usage.as_ref().unwrap();
    let schemas: Vec<(&str, i64)> = usage
        .schemas
        .iter()
        .map(|s| (s.schema.as_str(), s.writes_24h))
        .collect();
    assert_eq!(
        schemas,
        [
            ("cameras", 22000),
            ("toast_pos", 8600),
            ("app_bookkeeping", 100)
        ]
    );
    assert_eq!(
        usage.last_write_at.as_deref(),
        Some("2026-11-30T00:53:20+00:00")
    );
    assert!(
        usage.top_tables[1].upserting,
        "toast_pos.orders carries deletes"
    );

    assert!(!stats.tenants[2].compaction.as_ref().unwrap().stalled);
}

#[tokio::test]
async fn the_totals_cover_what_was_read_and_say_what_was_not() {
    let (cp, dp) = (control_plane().await, data_plane().await);
    let fleet = read(&cp, pool(&dp), None).await.fleet;

    assert_eq!(
        (fleet.tenants, fleet.unread, fleet.stalled),
        (3, 1, Some(1))
    );
    assert_eq!(fleet.tier.as_deref(), Some("critical"));
    assert_eq!(fleet.bytes, Some(6200));
    assert_eq!(fleet.writes_24h, Some(30712));
    assert_eq!(fleet.live_files, Some(32885));
    assert_eq!(fleet.backlog_files, Some(14000));
    assert_eq!(fleet.health_age_secs, Some(60));
    // 9131 waits, 9000 of them at or under a minute.
    assert_eq!(fleet.long_write_lock_waits, Some(131));
}

#[tokio::test]
async fn the_pods_counters_come_from_both_of_their_endpoints() {
    let (cp, dp) = (control_plane().await, data_plane().await);
    let stats = read(&cp, pool(&dp), None).await;

    let pods = &stats.data_planes[0].pods;
    assert_eq!(stats.data_planes[0].name, "analytics");
    assert_eq!(pods.len(), 1);
    let c = pods[0].counters.as_ref().unwrap();
    assert_eq!((c.connections_active, c.queries_active), (48, 3));
    assert_eq!(c.connections_rejected, 25);
    assert_eq!((c.instances_resident, c.max_instances), (Some(3), Some(3)));
    assert_eq!(c.long_write_lock_waits, Some(131));
    assert_eq!(c.write_lock_holds, None, "not exported by this Airhouse");
}

/// A bounded operator sees their own orgs' tenants, totals over those, and no
/// tenant that belongs to no org. The pods are the deployment's and stay.
#[tokio::test]
async fn a_bounded_caller_gets_only_their_orgs() {
    let (cp, dp) = (control_plane().await, data_plane().await);
    let stats = read(&cp, pool(&dp), Some(&[ACME])).await;

    let ids: Vec<&str> = stats.tenants.iter().map(|t| t.tenant_id.as_str()).collect();
    assert_eq!(ids, ["oxy-ws-acme"]);
    assert_eq!(stats.fleet.bytes, Some(1200));
    assert_eq!((stats.fleet.unread, stats.fleet.stalled), (0, Some(0)));
    assert_eq!(stats.fleet.tier.as_deref(), Some("healthy"));
    assert!(stats.runs.iter().all(|r| r.tenant_id == "oxy-ws-acme"));
    assert_eq!(stats.runs.len(), 1);
    assert!(stats.events.is_empty(), "pokehouse's event is not theirs");
    assert_eq!(stats.data_planes.len(), 1);
}

/// One report failing must not blank the rest, and the values it would have
/// filled are absent, not zero.
#[tokio::test]
async fn a_report_that_fails_is_named_and_leaves_no_zeros() {
    let cp = MockServer::start().await;
    mount(
        &cp,
        "/api/maintenance",
        503,
        serde_json::json!({ "available": false, "reason": "cannot list tenants: pool timed out" }),
    )
    .await;
    mount(
        &cp,
        "/api/usage",
        200,
        serde_json::json!({ "available": true, "tenants": [
            { "tenant": "pokehouse", "bytes": 5000, "rows": 9000, "writes_24h": 7, "tables": [] } ] }),
    )
    .await;
    let stats = read(&cp, Vec::new(), None).await;

    assert_eq!(stats.sources.health.state, "unavailable");
    assert_eq!(
        stats.sources.health.reason.as_deref(),
        Some("Airhouse answered 503: cannot list tenants: pool timed out")
    );
    assert_eq!(stats.sources.usage.state, "ok");
    assert_eq!(stats.sources.runs.state, "unavailable");
    // The history was not read, so nobody checked for a stall: not "0 stalled".
    assert_eq!(stats.fleet.stalled, None);
    assert_eq!(stats.version, None);
    assert_eq!(stats.fleet.bytes, Some(5000));
    assert_eq!(stats.fleet.tier, None);
    assert_eq!(stats.fleet.live_files, None);
    assert_eq!(stats.fleet.backlog_files, None);
    let poke = stats
        .tenants
        .iter()
        .find(|t| t.tenant_id == "pokehouse")
        .unwrap();
    assert!(poke.health.is_none() && poke.health_error.is_none());
    assert!(poke.compaction.is_none());
}

/// Without the pods' addresses the section is "not configured", and no tenant
/// gets a queries column of zeros.
#[tokio::test]
async fn no_data_plane_hosts_is_not_configured() {
    let cp = control_plane().await;
    let stats = read(&cp, Vec::new(), None).await;

    assert_eq!(stats.sources.data_planes.state, "not_configured");
    assert_eq!(
        stats.sources.data_planes.reason.as_deref(),
        Some("AIRHOUSE_DP_STATS_HOSTS is not set")
    );
    assert!(stats.data_planes.is_empty());
    assert!(stats.tenants.iter().all(|t| t.queries.is_none()));
    assert_eq!(stats.fleet.long_write_lock_waits, None);
}

#[tokio::test]
async fn a_pool_whose_pods_do_not_answer_is_unavailable() {
    let cp = control_plane().await;
    let pools = vec![DataPlanePool {
        name: "serving".into(),
        host: "127.0.0.1:1".into(),
    }];
    let stats = read(&cp, pools, None).await;

    assert_eq!(stats.sources.data_planes.state, "unavailable");
    let pod = &stats.data_planes[0].pods[0];
    assert!(pod.counters.is_none());
    assert!(
        pod.error
            .as_deref()
            .unwrap()
            .starts_with("no answer from Airhouse")
    );
}

/// Oxy has a row for a tenant that Airhouse does not list: shown, and first.
/// With Airhouse down nothing is listed, so that is not a finding about any
/// one tenant.
#[tokio::test]
async fn a_tenant_airhouse_does_not_list_is_shown_only_when_airhouse_answered() {
    let cp = MockServer::start().await;
    mount(
        &cp,
        "/api/usage",
        200,
        serde_json::json!({ "available": true, "tenants": [
            { "tenant": "pokehouse", "bytes": 1, "tables": [] } ] }),
    )
    .await;
    let stats = read(&cp, Vec::new(), None).await;
    let acme = &stats.tenants[0];
    assert_eq!(acme.tenant_id, "oxy-ws-acme");
    assert!(!acme.known_to_airhouse);
    assert_eq!(stats.fleet.unread, 1);

    let down = MockServer::start().await;
    let stats = read(&down, Vec::new(), None).await;
    assert!(stats.tenants.is_empty());
    assert_eq!(stats.sources.usage.state, "unavailable");
}

#[test]
fn a_deployment_without_airhouse_says_so() {
    let stats = assemble::not_configured(now());
    assert!(!stats.configured);
    assert_eq!(stats.sources.health.state, "not_configured");
    assert!(stats.tenants.is_empty());
}
