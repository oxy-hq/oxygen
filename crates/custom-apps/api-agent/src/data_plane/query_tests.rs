use super::*;
use serde_json::json;

#[test]
fn json_objects_to_table_aligned_columns() {
    let objects = vec![json!({ "a": 1, "b": "x" }), json!({ "a": 2, "b": "y" })];
    let table = json_objects_to_table(objects, false);
    assert_eq!(table.columns, vec!["a", "b"]);
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.rows[0], vec![json!(1), json!("x")]);
    assert_eq!(table.rows[1], vec![json!(2), json!("y")]);
    assert!(!table.truncated);
}

#[test]
fn json_objects_to_table_empty_input() {
    let table = json_objects_to_table(vec![], false);
    assert!(table.columns.is_empty());
    assert!(table.rows.is_empty());
    assert!(!table.truncated);
}

#[test]
fn json_objects_to_table_missing_cells_become_null() {
    let objects = vec![json!({ "a": 1 }), json!({ "a": 2, "b": "hello" })];
    let table = json_objects_to_table(objects, false);
    assert_eq!(table.columns, vec!["a", "b"]);
    // First row is missing "b"
    assert_eq!(table.rows[0], vec![json!(1), JsonValue::Null]);
    assert_eq!(table.rows[1], vec![json!(2), json!("hello")]);
}

#[test]
fn json_objects_to_table_truncated_flag_propagated() {
    let table = json_objects_to_table(vec![json!({ "a": 1 })], true);
    assert!(table.truncated);
}

#[test]
fn query_request_takes_params_and_runs_without_them() {
    let with: QueryRequest =
        serde_json::from_str(r#"{"sql":"x","params":{"a":"v","n":1,"z":null}}"#).unwrap();
    assert_eq!(
        with.params.map(JsonValue::Object),
        Some(json!({ "a": "v", "n": 1, "z": null }))
    );
    // What every SDK before `params` sends.
    let without: QueryRequest = serde_json::from_str(r#"{"sql":"x"}"#).unwrap();
    assert!(without.params.is_none());
}

#[test]
fn query_request_rejects_unknown_fields() {
    let r: Result<QueryRequest, _> = serde_json::from_str(r#"{"sql":"x","extra":1}"#);
    assert!(r.is_err(), "unknown field `extra` should be rejected");
}

/// A warehouse that fails every statement with one SQLSTATE, the way Airhouse
/// answers a read it has no room for (`53300`, its live tenant-instance cap).
struct FailsWith(&'static str);

#[async_trait::async_trait]
impl DatabaseConnector for FailsWith {
    fn dialect(&self) -> agentic_core::connector::SqlDialect {
        agentic_core::connector::SqlDialect::Postgres
    }

    async fn execute_query(
        &self,
        _sql: &str,
        _sample_limit: u64,
    ) -> Result<agentic_core::connector::ExecutionResult, ConnectorError> {
        panic!("the query proxy reads through execute_query_full")
    }

    async fn execute_query_full(
        &self,
        sql: &str,
    ) -> Result<agentic_core::result::TypedRowStream, ConnectorError> {
        Err(ConnectorError::QueryFailed(
            agentic_connector::QueryFailedDetails {
                sql: sql.to_string(),
                message: "pod is at its live tenant-instance cap (3/3)".to_string(),
                code: Some(self.0.to_string()),
                ..Default::default()
            },
        ))
    }
}

async fn status_and_body(code: &'static str) -> (StatusCode, JsonValue) {
    let Err(resp) = run_sql_query(Arc::new(FailsWith(code)), "SELECT 1", false).await else {
        panic!("a failing warehouse must not answer rows");
    };
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/// The staging canary's page read `400 "query failed"` for two weeks while the
/// warehouse was only full (2026-12-13). A refusal for capacity is the
/// warehouse saying "not now": the caller should retry, so it is a 503 that
/// says so, not a 400 that blames the SQL.
#[tokio::test]
async fn a_warehouse_at_capacity_answers_a_retryable_503() {
    let (status, body) = status_and_body("53300").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], "warehouse_at_capacity");
    assert!(
        body["message"].as_str().unwrap().contains("retry"),
        "the reason must tell the caller to retry: {body}"
    );
    let (status, _) = status_and_body("57P03").await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "cannot_connect_now is the same 'not now'"
    );
}

#[tokio::test]
async fn a_query_the_warehouse_rejects_stays_a_400() {
    let (status, body) = status_and_body("42601").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["message"], "query failed; see server logs for details");
}
