//! `POST /projects/{project_id}/boot` end to end, through
//! `oxy-api-custom-apps-agent`'s production `routes()` (its compression
//! included) over a compiled workspace on DuckDB: the gate refuses a
//! boot before any item runs, exactly as it refuses `/query`; each item answers
//! what its single endpoint answers, a failing one included, without failing
//! the rest; a boot item is the same cache entry as its single request, and
//! never another project's. The stream's own shape (completion order, the
//! concurrency bound, a line before the slowest item finishes) is the crate's
//! unit tests' (`data_plane::boot`).

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use oxy_server::app_state::bare_app_state;
use oxy_workspace_runtime::thread_owner::OxyThreadOwnerLookup;
use sea_orm::DatabaseConnection;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

use crate::custom_app_procedure_run_fixture::{Fixture, compiled_workspace, fixture_with, send};

/// An in-memory DuckDB over the workspace's `data/` directory: no file of its
/// own, so no lock two test processes could contend for.
const CONFIG: &str =
    "databases:\n  - name: duck\n    type: duckdb\n    dataset: data/\nmodels: []\n";

/// One row, whose `label` is new on every warehouse read: two answers that
/// agree came from one read, i.e. the second was the cache.
const VIEW: &str = "name: orders\ndatasource: duck\nsql: |\n  SELECT uuid()::VARCHAR AS label\n\
                    dimensions:\n- name: label\n  type: string\n  expr: label\n\
                    measures:\n- name: n\n  type: count\n";
const TOPIC: &str = "name: orders\nviews:\n- orders\n";

const FILES: [(&str, &str); 4] = [
    ("config.yml", CONFIG),
    ("data/one.csv", "x\n1\n"),
    ("semantics/orders.view.yml", VIEW),
    ("semantics/orders.topic.yml", TOPIC),
];

async fn workspace() -> Fixture {
    fixture_with(&FILES).await
}

/// The whole surface over a replica's own state, as `oxy-server` mounts it.
fn surface(db: &DatabaseConnection) -> Router {
    let mut state = bare_app_state(oxy_server::app_state::BareAppStateParts {
        authz: oxy_access::enforcer(),
        compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(),
        compile_dispatcher: crate::no_compiles::factory(),
        monitoring: crate::no_monitoring::adapters(),
        compiled_revisions: oxy_compile_runtime::compiled_revisions(),
        workspace_opener: crate::workspace_ports::workspace_opener(),
        local_duckdb: crate::workspace_ports::local_duckdb(),
        feature_flags: crate::workspace_ports::feature_flags(),
        metric_usage: crate::workspace_ports::metric_usage(),
        tenancy: crate::workspace_ports::tenancy_membership(),
        platform_db: crate::workspace_ports::platform_db(),
    });
    let agentic = Arc::new(agentic_pipeline::state::new_agentic_state(
        CancellationToken::new(),
        db.clone(),
        Arc::new(OxyThreadOwnerLookup::new(db.clone())),
        agentic_runtime::state::RunObservers::none(),
    ));
    let drivers = agentic_pipeline::drivers::PipelineDrivers::agentic_drivers(
        agentic_pipeline::drivers::PipelineDeps {
            db: agentic.db.clone(),
            runtime: agentic.runtime.clone(),
            router: agentic.router.clone(),
        },
    );
    state.agentic_state = Some(agentic);
    oxy_api_custom_apps_agent::routes(
        &drivers,
        oxy_server::driver_seams::custom_apps_agent_state(&state),
    )
}

fn post(path: String) -> axum::http::request::Builder {
    Request::post(path).header(header::CONTENT_TYPE, "application/json")
}

fn request(path: String, body: &Value) -> Request<Body> {
    post(path).body(Body::from(body.to_string())).unwrap()
}

fn envelope(queries: Vec<Value>) -> Value {
    json!({ "v": 1, "queries": queries })
}

fn item(id: &str, kind: &str, body: &Value) -> Value {
    json!({ "id": id, "kind": kind, "body": body })
}

/// A boot's lines by id, asserting the stream's contract on the way: 200,
/// NDJSON, one JSON object per line, every id once.
async fn boot(app: &Router, project: Uuid, queries: Vec<Value>) -> Vec<(String, Value)> {
    let response = app
        .clone()
        .oneshot(request(
            format!("/projects/{project}/boot"),
            &envelope(queries),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/x-ndjson"
    );
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(text.ends_with('\n'), "every line ends: {text}");
    text.lines()
        .map(|line| {
            let line: Value = serde_json::from_str(line).expect("one JSON object per line");
            let id = line["id"].as_str().unwrap().to_string();
            let status = line["status"].as_u64().unwrap();
            (id, json!({ "status": status, "body": line["body"] }))
        })
        .collect()
}

fn line<'a>(lines: &'a [(String, Value)], id: &str) -> &'a Value {
    let found: Vec<_> = lines.iter().filter(|(i, _)| i == id).collect();
    assert_eq!(found.len(), 1, "{id} answered once: {lines:?}");
    &found[0].1
}

/// The single endpoint's answer, shaped as a line's `{status, body}`.
async fn single(app: &Router, project: Uuid, endpoint: &str, body: &Value) -> Value {
    let (status, body) = send(
        app,
        request(format!("/projects/{project}/{endpoint}"), body),
    )
    .await;
    json!({ "status": status.as_u16(), "body": body })
}

/// The value of `column` in the answer's one row.
fn cell(answer: &Value, column: &str) -> String {
    let body = &answer["body"];
    let at = body["columns"]
        .as_array()
        .unwrap()
        .iter()
        .position(|c| c == column)
        .unwrap_or_else(|| panic!("no {column} in {answer}"));
    body["rows"][0][at].as_str().unwrap().to_string()
}

/// A gate refusal is the whole answer, the one `/query` gives, and it comes
/// before the envelope is read: thirteen queries would be a 400 if anything
/// past the gate had looked at them.
#[tokio::test]
async fn the_gate_refuses_a_boot_as_it_refuses_a_query() {
    let f = workspace().await;
    let app = surface(&f.t.db);
    let thirteen = envelope(
        (0..13)
            .map(|i| item(&format!("q{i}"), "query", &json!({ "sql": "SELECT 1" })))
            .collect(),
    );
    let query = json!({ "sql": "SELECT 1" });
    // A foreign origin on the fixture's project, and a project nobody here may read.
    let cases = [
        (f.workspace_id, Some("https://elsewhere.example")),
        (Uuid::new_v4(), None),
    ];
    for (project, origin) in cases {
        let refused = |path: String, body: &Value| {
            let mut builder = post(path).header(header::HOST, "oxy.test");
            if let Some(origin) = origin {
                builder = builder.header(header::ORIGIN, origin);
            }
            builder.body(Body::from(body.to_string())).unwrap()
        };
        let (query_status, query_body) =
            send(&app, refused(format!("/projects/{project}/query"), &query)).await;
        assert!(
            query_status.is_client_error() && query_status != StatusCode::BAD_REQUEST,
            "precondition: the gate refuses /query: {query_status} {query_body}"
        );
        let response = app
            .clone()
            .oneshot(refused(format!("/projects/{project}/boot"), &thirteen))
            .await
            .unwrap();
        assert_ne!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .map(|v| v.as_bytes()),
            Some(&b"application/x-ndjson"[..]),
            "a refusal is not a stream"
        );
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        assert_eq!((status, &body), (query_status, &query_body), "{project}");
    }
}

/// Each item answers exactly what its single endpoint answers for the same
/// body, status and body, and one failing never fails the others.
#[tokio::test]
async fn each_item_answers_what_its_single_endpoint_answers() {
    let f = workspace().await;
    let app = surface(&f.t.db);
    let items = [
        ("rows", "query", json!({ "sql": "SELECT 42 AS n" })),
        ("empty", "query", json!({ "sql": "  " })),
        ("write", "query", json!({ "sql": "DELETE FROM one" })),
        (
            "typo",
            "query",
            json!({ "sql": "SELECT 1", "databse": "duck" }),
        ),
        (
            "count",
            "semantic",
            json!({ "topic": "orders", "measures": ["orders.n"] }),
        ),
        ("no-topic", "semantic", json!({ "measures": ["orders.n"] })),
        (
            "scope",
            "semantic",
            json!({ "topic": "orders", "measures": ["orders.n"], "scope": "world" }),
        ),
        (
            "unknown",
            "semantic",
            json!({ "topic": "orders", "measures": ["orders.nope"] }),
        ),
    ];
    let lines = boot(
        &app,
        f.workspace_id,
        items
            .iter()
            .map(|(id, kind, body)| item(id, kind, body))
            .collect(),
    )
    .await;
    assert_eq!(lines.len(), items.len());

    let line_of = |id| line(&lines, id).clone();
    assert_eq!(line_of("rows")["status"], 200);
    assert_eq!(line_of("rows")["body"]["rows"], json!([[42]]));
    assert_eq!(line_of("count")["status"], 200);
    assert_eq!(line_of("count")["body"]["rows"], json!([[1]]));
    assert_eq!(line_of("empty")["status"], 400);
    assert_eq!(line_of("write")["status"], 403);
    assert_eq!(line_of("typo")["status"], 400);
    assert_eq!(
        line_of("no-topic")["body"]["code"],
        "semantic_topic_missing"
    );
    assert_eq!(line_of("scope")["body"]["code"], "semantic_scope_unknown");
    assert_eq!(
        line_of("unknown")["body"]["code"],
        "semantic_compile_failed"
    );

    for (id, kind, body) in &items {
        let endpoint = if *kind == "query" {
            "query"
        } else {
            "semantic-query"
        };
        assert_eq!(
            single(&app, f.workspace_id, endpoint, body).await,
            line_of(id),
            "{id}: the boot line is the single endpoint's answer"
        );
    }
}

/// A boot item and the same single request are one cache entry: the single
/// request reads back the very row the boot item's warehouse read produced.
/// Another project asking the same never sees it.
#[tokio::test]
async fn a_boot_item_is_its_single_requests_cache_entry_in_its_project_only() {
    let first = workspace().await;
    let (second, _second_dir) = compiled_workspace(&first.t, &FILES).await;
    let app = surface(&first.t.db);
    let query = json!({
        "sql": format!("SELECT uuid()::VARCHAR AS u, '{}' AS marker", Uuid::new_v4())
    });
    let semantic =
        json!({ "topic": "orders", "dimensions": ["orders.label"], "measures": ["orders.n"] });

    let lines = boot(
        &app,
        first.workspace_id,
        vec![
            item("sql", "query", &query),
            item("model", "semantic", &semantic),
        ],
    )
    .await;
    let (booted_u, booted_label) = (
        cell(line(&lines, "sql"), "u"),
        cell(line(&lines, "model"), "label"),
    );

    let again = single(&app, first.workspace_id, "query", &query).await;
    assert_eq!(
        cell(&again, "u"),
        booted_u,
        "/query read the boot item's entry"
    );
    let again = single(&app, first.workspace_id, "semantic-query", &semantic).await;
    assert_eq!(
        cell(&again, "label"),
        booted_label,
        "/semantic-query read the boot item's entry"
    );

    let other = single(&app, second, "query", &query).await;
    assert_eq!(other["status"], 200, "{other}");
    assert_ne!(cell(&other, "u"), booted_u, "another project ran its own");
    let other = single(&app, second, "semantic-query", &semantic).await;
    assert_eq!(other["status"], 200, "{other}");
    assert_ne!(
        cell(&other, "label"),
        booted_label,
        "another project ran its own"
    );
}

/// The envelope is refused whole, through the mounted route, before any item
/// runs.
#[tokio::test]
async fn more_than_twelve_queries_is_a_400() {
    let f = workspace().await;
    let app = surface(&f.t.db);
    let thirteen = envelope(
        (0..13)
            .map(|i| item(&format!("q{i}"), "query", &json!({ "sql": "SELECT 1" })))
            .collect(),
    );
    let (status, body) = send(
        &app,
        request(format!("/projects/{}/boot", f.workspace_id), &thirteen),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "boot_too_many_queries");
}
