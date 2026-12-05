//! What the page needs to tell "Airhouse says no" from "Airhouse could not be
//! asked": the sources behind each list, unknown-tenant answers, cut lists, and
//! findings named by workspace.

use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::common::Scope;
use super::scope_tests::{ACME, owners};
use super::tests::{
    control_plane, ctx, data_plane, envelope, json_of, kinds, mount, now, pool, with_envelope,
};
use super::{activity, detail, overview, tenants};

fn not_found() -> Value {
    json!({"error": {"code": "not_found", "message": "no such tenant"}})
}

fn source(state: &str, reason: &str) -> Value {
    json!({"state": state, "reason": reason, "age_secs": null})
}

async fn tenant_answering(cp: &MockServer, body: Value) {
    mount(
        cp,
        "/api/v1/tenants/pokehouse",
        200,
        with_envelope("control", "cp-0", body),
    )
    .await;
}

async fn detail_page(cp: &MockServer, id: &str) -> Value {
    let owners = owners();
    let scope = Scope::new(&owners, None);
    let r = detail::read(&ctx(cp, vec![]), id).await;
    json_of(&detail::assemble(&r, id, &scope, now()).unwrap())
}

#[tokio::test]
async fn the_tenant_list_names_why_its_columns_may_be_dashes() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    mount(
        &cp,
        "/api/v1/tenants",
        200,
        with_envelope(
            "control",
            "cp-0",
            json!({
                "sources": {"health": source("unavailable", "pool timed out"),
                            "runs": source("disabled", "off")},
                "tenants": [{"tenant": "pokehouse"}]
            }),
        ),
    )
    .await;
    let owners = owners();
    let r = tenants::read(&ctx(&cp, vec![])).await;
    let page = json_of(&tenants::assemble(&r, &Scope::new(&owners, None), now()));
    let s = &page["sources"];
    assert_eq!(s["fleet"]["state"], "ok");
    assert_eq!(s["health"]["state"], "unavailable");
    assert_eq!(s["health"]["reason"], "pool timed out");
    assert_eq!(s["usage"]["state"], "ok", "Airhouse did not name it");
    assert_eq!(s["runs"]["state"], "not_configured");
}

#[tokio::test]
async fn when_the_tenant_list_failed_every_report_behind_it_repeats_that() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    mount(
        &cp,
        "/api/v1/tenants",
        503,
        json!({"error": {"code": "x", "message": "down"}}),
    )
    .await;
    let owners = owners();
    let r = tenants::read(&ctx(&cp, vec![])).await;
    let page = json_of(&tenants::assemble(&r, &Scope::new(&owners, None), now()));
    for key in ["fleet", "health", "usage", "runs"] {
        let s = &page["sources"][key];
        assert!(
            s.get("age_secs").is_none(),
            "{key}: no age on a failed read"
        );
        assert_eq!(s["state"], "unavailable", "{key}");
        assert_eq!(s["reason"], page["sources"]["fleet"]["reason"], "{key}");
    }
}

#[tokio::test]
async fn a_tenant_body_with_every_list_null_reads_and_says_why() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    tenant_answering(
        &cp,
        json!({
            "sources": {"usage": source("unavailable", "catalog timed out"),
                        "runs": source("unavailable", "no database"),
                        "events": source("disabled", "off")},
            "tenant": {"tenant": "pokehouse"},
            "schemas": null, "tables": null, "runs": null, "events": null
        }),
    )
    .await;
    let page = detail_page(&cp, "pokehouse").await;
    for list in ["schemas", "tables", "runs", "events"] {
        assert!(page[list].is_null(), "{list}");
    }
    assert_eq!(page["tenant"]["known_to_airhouse"], true);
    assert_eq!(page["sources"]["usage"]["reason"], "catalog timed out");
    assert_eq!(page["sources"]["runs"]["state"], "unavailable");
    assert_eq!(page["sources"]["events"]["state"], "not_configured");
    assert_eq!(page["sources"]["fleet"]["state"], "ok");
}

#[tokio::test]
async fn an_empty_list_is_read_and_empty_not_null() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    tenant_answering(
        &cp,
        json!({
            "tenant": {"tenant": "pokehouse"}, "schemas": [], "tables": [], "runs": [], "events": []
        }),
    )
    .await;
    let page = detail_page(&cp, "pokehouse").await;
    assert_eq!(page["schemas"], json!([]));
    assert_eq!(page["events"], json!([]));
}

#[tokio::test]
async fn airhouse_saying_it_has_no_such_tenant_is_false_and_the_fleet_read_is_ok() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    mount(&cp, "/api/v1/tenants/oxy-ws-new", 404, not_found()).await;
    mount(&cp, "/api/v1/tenants/oxy-ws-new/history", 404, not_found()).await;
    let page = detail_page(&cp, "oxy-ws-new").await;
    assert_eq!(page["tenant"]["known_to_airhouse"], false);
    assert_eq!(page["sources"]["fleet"]["state"], "ok");
    assert_eq!(page["sources"]["history"]["state"], "unavailable");
    assert_eq!(
        page["sources"]["history"]["reason"],
        "Airhouse has no tenant with this id"
    );
    assert!(page["schemas"].is_null());
}

#[tokio::test]
async fn a_404_with_no_body_is_an_older_airhouse_and_the_row_stays_unknown() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    // No route for the tenant: wiremock answers 404 with an empty body.
    let page = detail_page(&cp, "oxy-ws-new").await;
    assert!(page["tenant"].get("known_to_airhouse").unwrap().is_null());
    assert_eq!(page["sources"]["fleet"]["state"], "unsupported");
}

#[tokio::test]
async fn a_failed_tenant_read_is_null_not_false() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    mount(
        &cp,
        "/api/v1/tenants/oxy-ws-new",
        503,
        json!({"error": {"code": "x", "message": "down"}}),
    )
    .await;
    let page = detail_page(&cp, "oxy-ws-new").await;
    assert!(page["tenant"]["known_to_airhouse"].is_null());
    assert_eq!(page["sources"]["fleet"]["state"], "unavailable");
}

#[tokio::test]
async fn the_list_marks_known_and_unlisted_tenants() {
    let (cp, dp) = (control_plane().await, data_plane("dp-0").await);
    let owners = owners();
    let r = tenants::read(&ctx(&cp, vec![pool("serving", &dp)])).await;
    let page = json_of(&tenants::assemble(&r, &Scope::new(&owners, None), now()));
    let known: Vec<_> = page["tenants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["tenant_id"].as_str().unwrap(),
                t["known_to_airhouse"].clone(),
            )
        })
        .collect();
    assert_eq!(known[0], ("orphan", json!(true)));
    assert_eq!(known[3], ("oxy-ws-new", json!(false)));
}

/// A pod that is running more statements than the page lists.
async fn busy_pod(statements: usize) -> MockServer {
    let s = MockServer::start().await;
    let running: Vec<Value> = (0..statements)
        .map(|i| {
            json!({"query_id": format!("q{i}"), "tenant": "pokehouse", "user": null, "workload": null,
                   "state": "running", "started_at": null, "elapsed_ms": i, "state_ms": 0,
                   "in_transaction": false, "holds_write_lock": false, "op": null, "statement": null})
        })
        .collect();
    mount(
        &s,
        "/api/v1/activity",
        200,
        with_envelope(
            "data",
            "dp-0",
            json!({
                "statements": running, "write_locks": [], "truncated": false
            }),
        ),
    )
    .await;
    for kind in ["slow", "failed"] {
        Mock::given(method("GET"))
            .and(path("/api/v1/queries"))
            .and(query_param("kind", kind))
            .respond_with(ResponseTemplate::new(200).set_body_json(with_envelope(
                "data",
                "dp-0",
                json!({"kind": kind, "slow_threshold_ms": 1000, "queries": []}),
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
            "dp-0",
            json!({
                "since": "2026-12-04T09:00:00Z", "tracked": 0, "evicted": 0, "statements": []
            }),
        ),
    )
    .await;
    s
}

#[tokio::test]
async fn activity_is_truncated_when_the_running_list_was_cut() {
    let cp = control_plane().await;
    let owners = owners();
    let scope = Scope::new(&owners, None);
    for (count, cut) in [(200, false), (201, true)] {
        let dp = busy_pod(count).await;
        let r = activity::read(&ctx(&cp, vec![pool("serving", &dp)])).await;
        let page = json_of(&activity::assemble(&r, &scope, now()));
        assert_eq!(page["running"].as_array().unwrap().len(), 200);
        assert_eq!(page["truncated"], cut, "{count} running");
    }
}

#[tokio::test]
async fn a_finding_names_the_tenant_by_workspace_else_by_id_and_targets_the_id() {
    let (cp, dp) = (control_plane().await, data_plane("dp-0").await);
    let owners = owners();
    let scope = Scope::new(&owners, None);
    let overview::Read::V1(r) = overview::read(&ctx(&cp, vec![pool("serving", &dp)]), &scope).await
    else {
        panic!("a v1 Airhouse");
    };
    let page = json_of(&overview::assemble(&r, &scope, now()));
    let findings = page["findings"].as_array().unwrap();
    let title = |kind: &str, tenant: &str| {
        findings
            .iter()
            .find(|f| f["kind"] == kind && f["target"]["tenant_id"] == tenant)
            .map(|f| f["title"].as_str().unwrap().to_string())
    };
    assert_eq!(
        title("compaction_stalled", "pokehouse").as_deref(),
        Some("Compaction stalled on prod")
    );
    assert_eq!(
        title("write_lock_held", "pokehouse").as_deref(),
        Some("prod write lock held 4m 10s")
    );
    assert_eq!(
        title("tenant_unreadable", "orphan").as_deref(),
        Some("Airhouse could not read tenant orphan"),
        "Oxy has no workspace for it"
    );
}

#[tokio::test]
async fn too_many_tenants_to_sum_is_a_limit_and_not_a_finding() {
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
    assert_eq!(page["sources"]["history"]["state"], "unavailable");
    assert!(
        !kinds(&page).contains(&"source_unavailable".to_string()),
        "{:?}",
        page["findings"]
    );
}

#[tokio::test]
async fn a_failed_history_read_is_still_a_finding() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    mount(
        &cp,
        "/api/v1/tenants",
        200,
        with_envelope("control", "cp-0", json!({"tenants": []})),
    )
    .await;
    mount(
        &cp,
        "/api/v1/fleet/history",
        503,
        json!({"error": {"code": "x", "message": "down"}}),
    )
    .await;
    mount(
        &cp,
        "/api/v1/maintenance/events",
        200,
        with_envelope("control", "cp-0", json!({"events": []})),
    )
    .await;
    let owners = owners();
    let scope = Scope::new(&owners, None);
    let overview::Read::V1(r) = overview::read(&ctx(&cp, vec![]), &scope).await else {
        panic!("a v1 Airhouse");
    };
    let page = json_of(&overview::assemble(&r, &scope, now()));
    assert!(kinds(&page).contains(&"source_unavailable".to_string()));
}

#[tokio::test]
async fn a_tenant_removed_while_the_history_is_summed_is_skipped() {
    let cp = MockServer::start().await;
    mount(&cp, "/api/v1", 200, envelope("control", "cp-0")).await;
    let list = json!({"tenants": [{"tenant": "oxy-ws-acme"}, {"tenant": "oxy-ws-new"}]});
    mount(
        &cp,
        "/api/v1/tenants",
        200,
        with_envelope("control", "cp-0", list),
    )
    .await;
    mount(
        &cp,
        "/api/v1/maintenance/events",
        200,
        with_envelope("control", "cp-0", json!({"events": []})),
    )
    .await;
    mount(&cp, "/api/v1/tenants/oxy-ws-acme/history", 200, with_envelope("control", "cp-0", json!({
        "interval_secs": 86400,
        "points": [{"t": "2026-12-04T00:00:00Z", "bytes": 1200, "rows": 14, "live_files": 120,
                    "tables": 1, "backlog_files": 0, "writes_24h": 12}]
    }))).await;
    mount(&cp, "/api/v1/tenants/oxy-ws-new/history", 404, not_found()).await;
    let owners = owners();
    let orgs = [ACME];
    let scope = Scope::new(&owners, Some(&orgs));
    let overview::Read::V1(r) = overview::read(&ctx(&cp, vec![]), &scope).await else {
        panic!("a v1 Airhouse");
    };
    let page = json_of(&overview::assemble(&r, &scope, now()));
    assert_eq!(page["sources"]["history"]["state"], "ok");
    assert_eq!(page["history"]["points"][0]["bytes"], 1200);
}
