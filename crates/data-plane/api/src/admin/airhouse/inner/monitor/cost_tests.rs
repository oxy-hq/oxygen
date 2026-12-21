//! What a statement cost and how far a running one is, through the activity and
//! tenant pages: the figures come through as the pods sent them, absent stays absent
//! (never `0`), a wrong type drops its own figure and no row, and the merge across
//! pods keeps every row's figures with the row.

use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::common::Scope;
use super::scope_tests::owners;
use super::tests::{control_plane, ctx, json_of, mount, now, pool, tenant_ids, with_envelope};
use super::{activity, detail};

fn finished(id: &str, elapsed: u64, extra: Value) -> Value {
    let mut row = json!({
        "query_id": id, "tenant": "oxy-ws-acme", "outcome": "ok", "finished_at": "2026-12-04T10:00:00Z",
        "elapsed_ms": elapsed, "fingerprint": "fp"
    });
    row.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    row
}

fn running(id: &str, elapsed: u64, extra: Value) -> Value {
    let mut row = json!({
        "query_id": id, "tenant": "oxy-ws-acme", "state": "running", "elapsed_ms": elapsed, "state_ms": elapsed
    });
    row.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    row
}

async fn pod(name: &str, slow: Vec<Value>, run: Vec<Value>) -> MockServer {
    let s = MockServer::start().await;
    mount(
        &s,
        "/api/v1/activity",
        200,
        with_envelope(
            "data",
            name,
            json!({"statements": run, "write_locks": [], "truncated": false}),
        ),
    )
    .await;
    for (kind, rows) in [("slow", slow), ("failed", vec![]), ("recent", vec![])] {
        Mock::given(method("GET"))
            .and(path("/api/v1/queries"))
            .and(query_param("kind", kind))
            .respond_with(ResponseTemplate::new(200).set_body_json(with_envelope(
                "data",
                name,
                json!({"kind": kind, "slow_threshold_ms": 1000, "queries": rows}),
            )))
            .mount(&s)
            .await;
    }
    mount(
        &s,
        "/api/v1/statements",
        200,
        with_envelope("data", name, json!({"statements": []})),
    )
    .await;
    s
}

async fn page(pods: &[&MockServer]) -> Value {
    let cp = control_plane().await;
    let ctx = ctx(
        &cp,
        pods.iter()
            .enumerate()
            .map(|(i, p)| pool(&format!("p{i}"), p))
            .collect(),
    );
    let owners = owners();
    let r = activity::read(&ctx).await;
    json_of(&activity::assemble(&r, &Scope::new(&owners, None), now()))
}

fn figures() -> Value {
    json!({
        "bytes_read": 702988, "read_requests": 3, "bytes_written": 0, "rows_scanned": 99999,
        "cpu_seconds": 0.010, "peak_memory_bytes": 5900000, "peak_temp_bytes": 0
    })
}

#[tokio::test]
async fn a_slow_statements_figures_reach_the_page_as_the_pod_sent_them() {
    let p = pod("dp-0", vec![finished("s1", 4000, figures())], vec![]).await;
    let page = page(&[&p]).await;
    let row = &page["slow"][0];
    assert_eq!(row["bytes_read"], 702_988);
    assert_eq!(row["read_requests"], 3);
    assert_eq!(row["rows_scanned"], 99_999);
    assert_eq!(row["cpu_seconds"], 0.010);
    assert_eq!(row["peak_memory_bytes"], 5_900_000);
    assert_eq!(row["peak_temp_bytes"], 0, "a measured zero stays zero");
    assert_eq!(row["bytes_written"], 0);
    assert!(row.get("from_cache").is_none());
}

#[tokio::test]
async fn an_engine_that_sends_no_figures_gives_rows_without_any_key() {
    let p = pod(
        "dp-0",
        vec![finished("s1", 4000, json!({}))],
        vec![running("r1", 9, json!({}))],
    )
    .await;
    let page = page(&[&p]).await;
    let row = page["slow"][0].as_object().unwrap();
    for key in [
        "bytes_read",
        "read_requests",
        "bytes_written",
        "rows_scanned",
        "cpu_seconds",
        "peak_memory_bytes",
        "peak_temp_bytes",
        "from_cache",
    ] {
        assert!(
            !row.contains_key(key),
            "{key} must be absent, not null or 0"
        );
    }
    assert!(page["running"][0].get("progress_percent").is_none());
}

#[tokio::test]
async fn a_served_from_cache_row_says_so() {
    let cached =
        json!({"served_from": "cache", "bytes_read": 0, "cpu_seconds": 0, "from_cache": true});
    let p = pod("dp-0", vec![finished("c1", 3, cached)], vec![]).await;
    let page = page(&[&p]).await;
    assert_eq!(page["slow"][0]["from_cache"], true);
    assert_eq!(page["slow"][0]["bytes_read"], 0);
}

/// One pod's mistyped figure costs that figure, not the row and not the page.
#[tokio::test]
async fn a_wrong_type_drops_its_own_figure_and_leaves_every_row_in_place() {
    let bad = json!({"bytes_read": "lots", "cpu_seconds": -1, "read_requests": 4});
    let p = pod(
        "dp-0",
        vec![
            finished("bad", 5000, bad),
            finished("good", 4000, figures()),
        ],
        vec![running("r1", 9, json!({"progress_percent": "half"}))],
    )
    .await;
    let page = page(&[&p]).await;
    assert_eq!(tenant_ids(&page["slow"], "query_id"), ["bad", "good"]);
    let bad = &page["slow"][0];
    assert!(bad.get("bytes_read").is_none());
    assert!(bad.get("cpu_seconds").is_none());
    assert_eq!(bad["read_requests"], 4);
    assert_eq!(page["slow"][1]["bytes_read"], 702_988);
    assert_eq!(tenant_ids(&page["running"], "query_id"), ["r1"]);
    assert!(page["running"][0].get("progress_percent").is_none());
}

#[tokio::test]
async fn progress_is_kept_from_zero_to_a_hundred_and_absent_otherwise() {
    let rows = vec![
        running("r0", 90, json!({"progress_percent": 0})),
        running("r42", 80, json!({"progress_percent": 42.5})),
        running("r100", 70, json!({"progress_percent": 100})),
        running("r101", 60, json!({"progress_percent": 100.01})),
        running("rneg", 50, json!({"progress_percent": -3})),
        running("rbig", 40, json!({"progress_percent": 1e300})),
        running("rnull", 30, json!({"progress_percent": null})),
        running("rnone", 20, json!({})),
    ];
    let p = pod("dp-0", vec![], rows).await;
    let page = page(&[&p]).await;
    let by_id = |id: &str| {
        page["running"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["query_id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(
        by_id("r0")["progress_percent"],
        0.0,
        "a measured 0% is shown as 0"
    );
    assert_eq!(by_id("r42")["progress_percent"], 42.5);
    assert_eq!(by_id("r100")["progress_percent"], 100.0);
    for id in ["r101", "rneg", "rbig", "rnull", "rnone"] {
        assert!(by_id(id).get("progress_percent").is_none(), "{id}");
    }
    assert_eq!(
        page["running"].as_array().unwrap().len(),
        8,
        "no row is dropped"
    );
}

/// Two pods, one of them an engine without the figures: the merged list keeps each
/// statement's figures with it, in elapsed order, and the old pod's rows stay bare.
#[tokio::test]
async fn pods_with_and_without_figures_merge_row_for_row() {
    let new = pod(
        "dp-new",
        vec![
            finished("a", 3000, figures()),
            finished("c", 1000, figures()),
        ],
        vec![running("r-new", 10, json!({"progress_percent": 12}))],
    )
    .await;
    let old = pod(
        "dp-old",
        vec![finished("b", 2000, json!({}))],
        vec![running("r-old", 20, json!({}))],
    )
    .await;
    let page = page(&[&new, &old]).await;
    assert_eq!(tenant_ids(&page["slow"], "query_id"), ["a", "b", "c"]);
    assert_eq!(page["slow"][0]["bytes_read"], 702_988);
    assert!(page["slow"][1].get("bytes_read").is_none());
    assert_eq!(page["slow"][2]["read_requests"], 3);
    assert_eq!(tenant_ids(&page["running"], "query_id"), ["r-old", "r-new"]);
    assert!(page["running"][0].get("progress_percent").is_none());
    assert_eq!(page["running"][1]["progress_percent"], 12.0);
}

#[tokio::test]
async fn a_tenants_page_carries_its_slow_statements_figures_too() {
    let p = pod(
        "dp-0",
        vec![finished("s1", 4000, figures())],
        vec![running("r1", 9, json!({"progress_percent": 7}))],
    )
    .await;
    let cp = control_plane().await;
    // The tenant page also reads the pod's tenant list.
    mount(
        &p,
        "/api/v1/pod/tenants",
        200,
        with_envelope("data", "dp-0", json!({"tenants": []})),
    )
    .await;
    let ctx = ctx(&cp, vec![pool("serving", &p)]);
    let owners = owners();
    let r = detail::read(&ctx, "oxy-ws-acme").await;
    let page =
        json_of(&detail::assemble(&r, "oxy-ws-acme", &Scope::new(&owners, None), now()).unwrap());
    assert_eq!(page["slow"][0]["bytes_read"], 702_988);
    assert_eq!(page["slow"][0]["cpu_seconds"], 0.010);
    assert_eq!(page["running"][0]["progress_percent"], 7.0);
}
