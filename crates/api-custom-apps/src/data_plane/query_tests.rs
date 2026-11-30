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

// ── SELECT gate tests ─────────────────────────────────────────────────

#[test]
fn is_read_only_sql_plain_select() {
    assert!(is_read_only_sql("SELECT 1"));
}

#[test]
fn is_read_only_sql_lowercase_select() {
    assert!(is_read_only_sql("select * from t"));
}

#[test]
fn is_read_only_sql_with_clause() {
    assert!(is_read_only_sql("WITH cte AS (SELECT 1) SELECT * FROM cte"));
}

#[test]
fn is_read_only_sql_leading_whitespace() {
    assert!(is_read_only_sql("   \t\n SELECT 1"));
}

#[test]
fn is_read_only_sql_leading_line_comment() {
    assert!(is_read_only_sql("-- get totals\nSELECT count(*) FROM t"));
}

#[test]
fn is_read_only_sql_leading_block_comment() {
    assert!(is_read_only_sql("/* analytics */ SELECT 1"));
}

#[test]
fn is_read_only_sql_mixed_comments_and_ws() {
    assert!(is_read_only_sql(
        "-- line\n/* block */ \n WITH x AS (SELECT 1) SELECT * FROM x"
    ));
}

#[test]
fn is_read_only_sql_rejects_delete() {
    assert!(!is_read_only_sql("DELETE FROM t WHERE id = 1"));
}

#[test]
fn is_read_only_sql_rejects_insert() {
    assert!(!is_read_only_sql("INSERT INTO t VALUES (1)"));
}

#[test]
fn is_read_only_sql_rejects_drop() {
    assert!(!is_read_only_sql("DROP TABLE t"));
}

#[test]
fn is_read_only_sql_rejects_update() {
    assert!(!is_read_only_sql("UPDATE t SET x = 1"));
}

#[test]
fn is_read_only_sql_rejects_multi_statement() {
    // `SELECT 1; DROP TABLE x` passes the first-token check but fails
    // the statement-terminator check. The outer-LIMIT subquery wrap
    // makes the DROP unreachable on warehouses that reject multi-
    // statement subqueries (BigQuery, Snowflake), but DuckDB and
    // ClickHouse have permissive parsers — we reject at the gate so
    // security doesn't depend on per-warehouse quirks.
    assert!(!is_read_only_sql("SELECT 1; DROP TABLE x"));
}

#[test]
fn is_read_only_sql_rejects_trailing_semicolon() {
    // `SELECT 1;` is a single statement but the trailing `;` is rejected
    // to keep the rule simple ("no unquoted `;` at all"). `wrap_with_limit`
    // strips trailing semicolons defensively anyway, so callers don't
    // need to worry about them — but the gate stays strict.
    assert!(!is_read_only_sql("SELECT 1;"));
}

#[test]
fn is_read_only_sql_allows_semicolon_inside_string_literal() {
    // Semicolons inside string literals are not statement terminators —
    // gate must not reject legitimate SQL like `WHERE name = 'a;b'`.
    assert!(is_read_only_sql("SELECT * FROM t WHERE name = 'a;b'"));
}

#[test]
fn is_read_only_sql_allows_escaped_single_quote_in_string() {
    // Standard SQL: '' is the escape for a single quote inside a string
    // literal. `'a''b;c'` is a single string containing `a'b;c` — the `;`
    // is inside the literal and must not trip the terminator check.
    assert!(is_read_only_sql("SELECT * FROM t WHERE name = 'a''b;c'"));
}

#[test]
fn is_read_only_sql_allows_semicolon_inside_dollar_quoted_string() {
    // PostgreSQL dollar-quoted strings: `$tag$ ... $tag$`. Semicolons
    // inside are part of the literal, not statement terminators.
    assert!(is_read_only_sql(
        "SELECT $foo$ has ; semicolons $foo$ AS literal"
    ));
}

#[test]
fn is_read_only_sql_rejects_semicolon_after_string_literal() {
    // A string literal closes; then a real terminator follows.
    assert!(!is_read_only_sql("SELECT 'safe'; DROP TABLE x"));
}

#[test]
fn is_read_only_sql_allows_semicolon_inside_block_comment() {
    // Block comments can contain anything including `;`.
    assert!(is_read_only_sql("SELECT 1 /* harmless ; comment */ FROM t"));
}

#[test]
fn is_read_only_sql_allows_semicolon_inside_line_comment() {
    // Line comments terminate at newline; `;` inside a line comment is
    // not a statement terminator.
    assert!(is_read_only_sql("SELECT 1 -- harmless ; comment\nFROM t"));
}

// ── wrap_with_limit tests ─────────────────────────────────────────────

#[test]
fn limit_wrap_strips_trailing_semicolon() {
    let wrapped = wrap_with_limit("SELECT 1;", 10000);
    assert!(
        wrapped.contains("SELECT 1\n"),
        "semicolon should be stripped"
    );
    assert!(
        !wrapped.contains("SELECT 1;"),
        "raw semicolon must not appear before closing paren"
    );
}

#[test]
fn limit_wrap_strips_trailing_whitespace_and_semicolon() {
    // "SELECT 1 ;" — space between statement and semicolon
    let wrapped = wrap_with_limit("SELECT 1 ;", 10000);
    assert!(!wrapped.contains(";"), "semicolon must be stripped");
}

#[test]
fn limit_wrap_clean_query_unchanged() {
    let wrapped = wrap_with_limit("SELECT 1", 10000);
    assert!(wrapped.starts_with("SELECT * FROM (\nSELECT 1\n)"));
}

#[test]
fn limit_wrap_applies_max_rows() {
    let wrapped = wrap_with_limit("SELECT 1", 42);
    assert!(wrapped.ends_with("LIMIT 42"));
}
