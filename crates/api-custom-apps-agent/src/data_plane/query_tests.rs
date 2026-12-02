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
