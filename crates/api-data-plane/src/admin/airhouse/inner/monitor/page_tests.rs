//! The tenant, activity, pods and maintenance endpoints against the stand-ins
//! of `tests.rs`.

use serde_json::{Value, json};
use wiremock::MockServer;

use super::common::Scope;
use super::scope_tests::{ACME, owners};
use super::tests::{
    control_plane, ctx, data_plane, envelope, event, json_of, mount, now, pool, tenant_ids,
    with_envelope,
};
use super::{activity, detail, maintenance, pods, tenants};

#[tokio::test]
async fn the_tenant_list_goes_worst_first_with_traffic_and_unlisted_tenants_last() {
    let (cp, dp) = (control_plane().await, data_plane("dp-0").await);
    let owners = owners();
    let scope = Scope::new(&owners, None);
    let r = tenants::read(&ctx(&cp, vec![pool("serving", &dp)])).await;
    let page = json_of(&tenants::assemble(&r, &scope, now()));

    assert_eq!(
        tenant_ids(&page["tenants"], "tenant_id"),
        ["orphan", "pokehouse", "oxy-ws-acme", "oxy-ws-new"]
    );
    assert_eq!(
        page["sources"]["health"],
        json!({"state": "ok", "reason": null, "age_secs": 40}),
        "the health report's age comes through"
    );
    let rows = page["tenants"].as_array().unwrap();
    assert_eq!(rows[0]["health_error"], "scan timed out");
    assert!(
        rows[0]["workspace_name"].is_null(),
        "Oxy has no workspace for it"
    );
    assert_eq!(rows[1]["workspace_name"], "prod");
    assert_eq!(rows[1]["maintenance"]["stalled"], true);
    assert_eq!(rows[1]["traffic"]["queries_1h"], 957);
    assert_eq!(rows[1]["traffic"]["write_lock_held_ms"], 250000);
    assert!(rows[0]["traffic"].is_null(), "no pod served it");
    assert_eq!(rows[3]["known_to_airhouse"], false);
    assert!(rows[3]["storage"].is_null() && rows[3]["traffic"].is_null());
    assert_eq!(
        (page["total"].as_u64(), page["truncated"].as_bool()),
        (Some(4), Some(false))
    );
}

#[tokio::test]
async fn a_tenant_list_past_the_cap_keeps_the_first_rows_and_says_it_cut() {
    let cp = MockServer::start().await;
    mount(
        &cp,
        "/api/v1",
        200,
        with_envelope("control", "cp-0", json!({"endpoints": []})),
    )
    .await;
    let listed: Vec<Value> = (0..tenants::MAX_TENANT_ROWS + 1)
        .map(|i| json!({"tenant": format!("t{i:04}"), "status": "active", "tier": "healthy", "reasons": [],
            "health_error": null, "usage_error": null, "storage": null, "writes_24h": null,
            "last_write_at": null, "compaction": null, "maintenance": null}))
        .collect();
    mount(
        &cp,
        "/api/v1/tenants",
        200,
        with_envelope(
            "control",
            "cp-0",
            json!({
        "sources": {"health": null, "usage": null, "runs": null, "events": null, "history": null},
        "tenants": listed}),
        ),
    )
    .await;
    let owners = owners();
    let r = tenants::read(&ctx(&cp, vec![])).await;
    let page = json_of(&tenants::assemble(&r, &Scope::new(&owners, None), now()));

    let ids = tenant_ids(&page["tenants"], "tenant_id");
    assert_eq!(ids.len(), tenants::MAX_TENANT_ROWS);
    // Airhouse's order is kept, so its first (worst) tenants are the ones shown.
    assert_eq!((ids[0].as_str(), ids[499].as_str()), ("t0000", "t0499"));
    assert_eq!(page["truncated"], true);
    // 501 listed, and the tenants Oxy has that Airhouse did not list.
    let unlisted = Scope::new(&owners, None).known_tenants().len();
    assert_eq!(
        page["total"].as_u64(),
        Some((tenants::MAX_TENANT_ROWS + 1 + unlisted) as u64)
    );
}

#[tokio::test]
async fn without_pods_no_tenant_has_traffic_and_the_source_says_so() {
    let cp = control_plane().await;
    let owners = owners();
    let r = tenants::read(&ctx(&cp, vec![])).await;
    let page = json_of(&tenants::assemble(&r, &Scope::new(&owners, None), now()));
    assert_eq!(page["sources"]["pods"]["state"], "not_configured");
    assert!(
        page["tenants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["traffic"].is_null())
    );
}

#[tokio::test]
async fn a_bounded_tenant_list_has_no_other_orgs_tenants() {
    let (cp, dp) = (control_plane().await, data_plane("dp-0").await);
    let owners = owners();
    let orgs = [ACME];
    let r = tenants::read(&ctx(&cp, vec![pool("serving", &dp)])).await;
    let page = json_of(&tenants::assemble(
        &r,
        &Scope::new(&owners, Some(&orgs)),
        now(),
    ));
    assert_eq!(
        tenant_ids(&page["tenants"], "tenant_id"),
        ["oxy-ws-acme", "oxy-ws-new"]
    );
}

async fn tenant_page(
    cp: &MockServer,
    dp: &MockServer,
    id: &str,
    orgs: Option<&[uuid::Uuid]>,
) -> Option<Value> {
    let owners = owners();
    let scope = Scope::new(&owners, orgs);
    let r = detail::read(&ctx(cp, vec![pool("serving", dp)]), id).await;
    detail::assemble(&r, id, &scope, now()).map(|p| json_of(&p))
}

#[tokio::test]
async fn a_tenant_page_has_airhouses_detail_and_only_this_tenants_pod_activity() {
    let (cp, dp) = (control_plane().await, data_plane("dp-0").await);
    mount(&cp, "/api/v1/tenants/pokehouse", 200, with_envelope("control", "cp-0", json!({
        "sources": {}, "tenant": {"tenant": "pokehouse", "tier": "critical", "reasons": []},
        "schemas": [{"schema": "cameras", "tables": 1, "bytes": 1, "rows": 1, "live_files": 1, "writes_24h": 9}],
        "tables": [{"table_id": 2, "schema": "cameras", "table": "events", "bytes": 1, "rows": 1,
                    "live_files": 1, "avg_file_bytes": 1, "writes_24h": 9, "delete_files": 0,
                    "upserting": false, "last_write_at": null, "tier": null, "reasons": [],
                    "small_files": null, "backlog_files": null}],
        "runs": [{"started_at": "2026-12-03T17:30:00Z", "stop_reason": "Stalled", "dry_run": false}],
        "events": [{"table_id": 7, "detail": "schema mismatch", "files": 3, "first_seen": "a", "last_seen": "b", "seen_count": 2}]
    }))).await;
    mount(
        &cp,
        "/api/v1/tenants/pokehouse/history",
        503,
        json!({"error": {"code": "history_disabled", "message": "sampler is off"}}),
    )
    .await;
    let page = tenant_page(&cp, &dp, "pokehouse", None).await.unwrap();

    assert_eq!(page["tenant"]["tenant_id"], "pokehouse");
    assert_eq!(page["tenant"]["traffic"]["queries_1h"], 957);
    assert_eq!(page["schemas"][0]["schema"], "cameras");
    assert_eq!(page["tables"][0]["table"], "events");
    assert!(
        page["runs"][0].get("tenant").is_none(),
        "the page's runs carry no tenant of their own"
    );
    assert_eq!(page["events"][0]["table_id"], 7);
    assert_eq!(tenant_ids(&page["running"], "query_id"), ["a1"]);
    assert_eq!(page["running"][0]["pod"], "dp-0");
    assert_eq!(tenant_ids(&page["slow"], "query_id"), ["s1"]);
    assert_eq!(page["top"].as_array().unwrap().len(), 1);
    assert_eq!(page["top"][0]["calls"], 10);
    assert!(page["history"].is_null());
    assert_eq!(
        page["sources"]["history"]["state"], "not_configured",
        "the sampler is off: a setting, not a failure"
    );
}

#[tokio::test]
async fn a_tenant_outside_the_callers_scope_or_unknown_everywhere_is_a_404() {
    let (cp, dp) = (control_plane().await, data_plane("dp-0").await);
    mount(
        &cp,
        "/api/v1/tenants/pokehouse",
        200,
        with_envelope(
            "control",
            "cp-0",
            json!({"tenant": {"tenant": "pokehouse"}}),
        ),
    )
    .await;
    let acme = [ACME];
    assert!(
        tenant_page(&cp, &dp, "pokehouse", Some(&acme))
            .await
            .is_none(),
        "another org's tenant"
    );
    assert!(
        tenant_page(&cp, &dp, "orphan", Some(&acme)).await.is_none(),
        "no workspace, so no org"
    );
    // Unbounded, and neither Airhouse (the mock has no such route) nor Oxy has it.
    assert!(tenant_page(&cp, &dp, "nobody", None).await.is_none());
    // Oxy has it, Airhouse answers that it has no such tenant: shown, with
    // nothing known.
    mount(
        &cp,
        "/api/v1/tenants/oxy-ws-new",
        404,
        json!({"error": {"code": "not_found", "message": "no such tenant"}}),
    )
    .await;
    let page = tenant_page(&cp, &dp, "oxy-ws-new", Some(&acme))
        .await
        .unwrap();
    assert_eq!(page["tenant"]["known_to_airhouse"], false);
}

#[tokio::test]
async fn bounded_activity_has_no_other_orgs_row_in_any_list() {
    let (cp, dp) = (control_plane().await, data_plane("dp-0").await);
    let owners = owners();
    let ctx = ctx(&cp, vec![pool("serving", &dp)]);
    let r = activity::read(&ctx).await;

    let all = json_of(&activity::assemble(&r, &Scope::new(&owners, None), now()));
    assert_eq!(
        tenant_ids(&all["write_locks"], "tenant_id"),
        ["pokehouse", "oxy-ws-acme"],
        "longest held first"
    );
    assert_eq!(
        tenant_ids(&all["running"], "query_id"),
        ["b1", "a1"],
        "longest running first"
    );
    assert_eq!(
        tenant_ids(&all["slow"], "query_id"),
        ["s2", "s1"],
        "slowest first"
    );
    assert_eq!(
        tenant_ids(&all["failed"], "query_id"),
        ["f2", "f1"],
        "newest first"
    );
    assert_eq!(all["slow_threshold_ms"], 1000);
    assert_eq!(all["write_locks"][0]["pod"], "dp-0");
    assert_eq!(all["write_locks"][0]["holder"]["idle"], true);

    let orgs = [ACME];
    let mine = json_of(&activity::assemble(
        &r,
        &Scope::new(&owners, Some(&orgs)),
        now(),
    ));
    for list in ["write_locks", "running", "slow", "failed", "top"] {
        let ids = tenant_ids(&mine[list], "tenant_id");
        assert!(
            !ids.is_empty() && ids.iter().all(|t| t == "oxy-ws-acme"),
            "{list}: {ids:?}"
        );
    }
}

#[tokio::test]
async fn the_pods_page_keeps_the_pools_and_says_why_a_pod_has_no_numbers() {
    let cp = control_plane().await;
    let (dp, old) = (data_plane("dp-0").await, MockServer::start().await);
    let r = pods::read(&ctx(
        &cp,
        vec![pool("serving", &dp), pool("analytics", &old)],
    ))
    .await;
    let page = json_of(&pods::assemble(&r, now()));

    assert_eq!(page["sources"]["pods"]["state"], "ok");
    let (serving, analytics) = (&page["pools"][0], &page["pools"][1]);
    assert_eq!(
        (serving["name"].as_str(), analytics["name"].as_str()),
        (Some("serving"), Some("analytics"))
    );
    let pod = &serving["pods"][0];
    assert!(pod["error"].is_null());
    assert_eq!(pod["pod"]["name"], "dp-0");
    assert_eq!(pod["pod"]["version"], "0.1.58");
    assert_eq!(pod["pod"]["connections"]["active"], 48);
    assert_eq!(pod["pod"]["series"]["points"].as_array().unwrap().len(), 2);
    let older = &analytics["pods"][0];
    assert_eq!(older["error"], "older Airhouse, no monitoring API");
    assert!(older["pod"].is_null());
}

#[tokio::test]
async fn the_maintenance_page_is_scoped_and_newest_first() {
    let cp = control_plane().await;
    let owners = owners();
    let r = maintenance::read(&ctx(&cp, vec![])).await;
    let all = json_of(&maintenance::assemble(
        &r,
        &Scope::new(&owners, None),
        now(),
    ));
    assert_eq!(
        tenant_ids(&all["runs"], "tenant_id"),
        ["oxy-ws-acme", "pokehouse"]
    );
    assert_eq!(all["runs"][1]["workspace_name"], "prod");

    let orgs = [ACME];
    let mine = json_of(&maintenance::assemble(
        &r,
        &Scope::new(&owners, Some(&orgs)),
        now(),
    ));
    assert_eq!(tenant_ids(&mine["runs"], "tenant_id"), ["oxy-ws-acme"]);
    assert_eq!(tenant_ids(&mine["events"], "tenant_id"), ["oxy-ws-acme"]);
    assert_eq!(mine["sources"]["runs"]["state"], "ok");
}

#[tokio::test]
async fn a_failed_read_leaves_the_other_list_alone() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    mount(
        &cp,
        "/api/v1/maintenance/runs",
        503,
        json!({"error": {"code": "not_available", "message": "no control-plane database"}}),
    )
    .await;
    mount(
        &cp,
        "/api/v1/maintenance/events",
        200,
        with_envelope(
            "control",
            "cp-0",
            json!({"events": [event("pokehouse", 7)]}),
        ),
    )
    .await;
    let owners = owners();
    let r = maintenance::read(&ctx(&cp, vec![])).await;
    let page = json_of(&maintenance::assemble(
        &r,
        &Scope::new(&owners, None),
        now(),
    ));
    assert_eq!(page["sources"]["runs"]["state"], "unavailable");
    assert_eq!(
        page["sources"]["runs"]["reason"],
        "Airhouse answered 503: no control-plane database"
    );
    assert!(page["runs"].as_array().unwrap().is_empty());
    assert_eq!(page["events"].as_array().unwrap().len(), 1);
}
