//! `/semantic-query`'s pure shaping: the row cap, the view-prefix strip, the
//! rollup reshape and the debug SQL's redaction.

use super::*;

#[test]
fn wrap_with_limit_appends_outer_limit() {
    let wrapped = wrap_with_limit("SELECT 1", 100);
    assert!(wrapped.starts_with("SELECT * FROM (\nSELECT 1\n)"));
    assert!(wrapped.ends_with("LIMIT 100"));
}

#[test]
fn wrap_with_limit_strips_trailing_semicolon() {
    let wrapped = wrap_with_limit("SELECT 1;", 100);
    assert!(!wrapped.contains("SELECT 1;"));
}

#[test]
fn strip_view_prefix_simplifies_single_view() {
    let cols = vec![
        "store_performance__store_id".to_string(),
        "store_performance__total_sales".to_string(),
    ];
    let rows = vec![vec![JsonValue::from(1), JsonValue::from(100.0)]];
    let (new_cols, new_rows) = strip_view_prefix(cols, rows);
    assert_eq!(new_cols, vec!["store_id", "total_sales"]);
    // Rows are unchanged in order; column positions match.
    assert_eq!(new_rows[0][0], JsonValue::from(1));
    assert_eq!(new_rows[0][1], JsonValue::from(100.0));
}

#[test]
fn strip_view_prefix_keeps_collisions_qualified() {
    // Two views both contribute a `store_id` dimension → keep
    // both qualified so the bundle gets unambiguous data.
    let cols = vec![
        "sales__store_id".to_string(),
        "inventory__store_id".to_string(),
    ];
    let rows = vec![vec![JsonValue::from(1), JsonValue::from(2)]];
    let (new_cols, _) = strip_view_prefix(cols.clone(), rows);
    assert_eq!(new_cols, cols, "collisions must keep view prefix");
}

#[test]
fn strip_view_prefix_leaves_already_bare_alone() {
    let cols = vec!["count".to_string(), "id".to_string()];
    let rows = vec![vec![JsonValue::from(1), JsonValue::from(2)]];
    let (new_cols, _) = strip_view_prefix(cols.clone(), rows);
    assert_eq!(new_cols, cols);
}

#[test]
fn strip_view_prefix_mixed_strips_only_uncollided() {
    let cols = vec![
        "sales__amount".to_string(),   // bare `amount` available, no collision
        "sales__store_id".to_string(), // bare `store_id` would collide with next
        "inventory__store_id".to_string(),
    ];
    let rows = vec![vec![
        JsonValue::from(10),
        JsonValue::from(1),
        JsonValue::from(2),
    ]];
    let (new_cols, _) = strip_view_prefix(cols, rows);
    assert_eq!(
        new_cols,
        vec!["amount", "sales__store_id", "inventory__store_id"]
    );
}

#[test]
fn bare_member_name_handles_unexpected_shapes() {
    assert_eq!(bare_member_name("view__member"), Some("member"));
    assert_eq!(bare_member_name("no_underscore"), None);
    // Defensive: airlayer doesn't emit triple-underscored names,
    // but if it ever does, the parser bails out rather than guess.
    assert_eq!(bare_member_name("view__weird__name"), None);
}

#[test]
fn preagg_columns_and_rows_reshapes_to_positional() {
    let value = serde_json::json!({
        "columns": ["store_id", "total"],
        "rows": [
            { "store_id": 1, "total": 10.5 },
            { "store_id": 2, "total": 20.0 },
        ],
    });
    let (cols, rows, truncated) = preagg_columns_and_rows(value, 10);
    assert_eq!(cols, vec!["store_id", "total"]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], vec![JsonValue::from(1), JsonValue::from(10.5)]);
    assert_eq!(rows[1], vec![JsonValue::from(2), JsonValue::from(20.0)]);
    assert!(!truncated);
}

#[test]
fn preagg_columns_and_rows_fills_missing_keys_with_null() {
    // The desync guard: a row object lacking a column must yield an
    // explicit null, not a short row that shifts every later column.
    let value = serde_json::json!({
        "columns": ["a", "b", "c"],
        "rows": [ { "a": 1, "c": 3 } ],
    });
    let (_, rows, _) = preagg_columns_and_rows(value, 10);
    assert_eq!(
        rows[0],
        vec![JsonValue::from(1), JsonValue::Null, JsonValue::from(3)]
    );
}

#[test]
fn preagg_columns_and_rows_truncates_at_the_boundary() {
    let mk = |n: usize| {
        serde_json::json!({
            "columns": ["a"],
            "rows": (0..n).map(|i| serde_json::json!({ "a": i })).collect::<Vec<_>>(),
        })
    };
    // Exactly at the cap: kept whole, not flagged.
    let (_, rows, truncated) = preagg_columns_and_rows(mk(3), 3);
    assert_eq!(rows.len(), 3);
    assert!(!truncated);
    // One over — which is what the `MAX_ROWS + 1` SQL limit produces.
    let (_, rows, truncated) = preagg_columns_and_rows(mk(4), 3);
    assert_eq!(rows.len(), 3);
    assert!(truncated);
}

#[test]
fn preagg_columns_and_rows_tolerates_a_shapeless_value() {
    let (cols, rows, truncated) = preagg_columns_and_rows(serde_json::json!({}), 10);
    assert!(cols.is_empty());
    assert!(rows.is_empty());
    assert!(!truncated);
}

#[test]
fn preagg_sql_limit_uses_the_same_wrapper_as_the_warehouse_path() {
    // Parity: both branches cap in SQL, and the rollup asks for one extra
    // row so `preagg_columns_and_rows` can still see the overflow.
    let wrapped = wrap_with_limit("SELECT 1", MAX_ROWS + 1);
    assert!(wrapped.ends_with(&format!("LIMIT {}", MAX_ROWS + 1)));
}

#[test]
fn redact_parquet_sources_hides_storage_locations() {
    let sql = "SELECT a FROM read_parquet('s3://bucket/key/part.parquet') GROUP BY a";
    let out = redact_parquet_sources(sql);
    assert!(!out.contains("s3://"), "{out}");
    assert_eq!(
        out, "SELECT a FROM read_parquet('<redacted>') GROUP BY a",
        "the query shape must survive redaction"
    );
}

#[test]
fn cap_and_flag_matches_the_rollup_boundary() {
    let obj = |i: usize| JsonValue::from(i);
    // Exactly at the cap: kept whole, not flagged — the same boundary
    // `preagg_columns_and_rows_truncates_at_the_boundary` asserts.
    let (rows, truncated) = cap_and_flag((0..MAX_ROWS).map(obj).collect(), false);
    assert_eq!(rows.len(), MAX_ROWS);
    assert!(!truncated);
    // One over, which is what the `MAX_ROWS + 1` wrap produces: flagged,
    // and the evidence row is dropped rather than served.
    let (rows, truncated) = cap_and_flag((0..MAX_ROWS + 1).map(obj).collect(), false);
    assert_eq!(rows.len(), MAX_ROWS);
    assert!(truncated);
}

#[test]
fn cap_and_flag_honours_the_connector_backstop() {
    // A wide-row byte truncation stops below MAX_ROWS; the length check
    // alone would call that a complete result.
    let (rows, truncated) = cap_and_flag(vec![JsonValue::from(1)], true);
    assert_eq!(rows.len(), 1);
    assert!(truncated);
}

#[test]
fn redact_parquet_sources_ignores_parens_inside_the_path() {
    // A `)` in an S3 key or state-dir path is structure to a naive counter
    // and would leak the rest of the path.
    let out = redact_parquet_sources("SELECT 1 FROM read_parquet('/data/a)b.parquet')");
    assert_eq!(out, "SELECT 1 FROM read_parquet('<redacted>')");
    assert!(!out.contains("b.parquet"));
}

#[test]
fn redact_parquet_sources_balances_nested_parens() {
    // Not a shape airlayer emits today, but a list/glob helper would
    // otherwise be cut mid-call and leave unbalanced SQL in the response.
    let out = redact_parquet_sources("SELECT 1 FROM read_parquet(list_value('a','b')) t");
    assert_eq!(out, "SELECT 1 FROM read_parquet('<redacted>') t");
}

#[test]
fn redact_parquet_sources_handles_several_and_leaves_other_sql_alone() {
    let sql = "SELECT * FROM read_parquet('/a.parquet')                    JOIN read_parquet('/b.parquet') USING (id)";
    let out = redact_parquet_sources(sql);
    assert_eq!(out.matches("'<redacted>'").count(), 2);
    assert!(!out.contains(".parquet"));
    assert_eq!(redact_parquet_sources("SELECT 1"), "SELECT 1");
    // Malformed input must not loop forever — and must not fall back to
    // emitting the remainder, which is how an injected unbalanced quote
    // would disclose a later real path.
    assert_eq!(
        redact_parquet_sources("read_parquet('unclosed"),
        "read_parquet('<redacted>'"
    );
    assert_eq!(
        redact_parquet_sources(
            "SELECT * FROM read_parquet('/real.parquet') \
             WHERE a = 'read_parquet('x'"
        ),
        "SELECT * FROM read_parquet('<redacted>') WHERE a = 'read_parquet('<redacted>'",
        "an injected unbalanced quote truncates instead of leaking the rest"
    );
}

#[test]
fn airhouse_managed_reports_the_dialect_it_actually_speaks() {
    // The invariant this file's fix rests on. `database_type` names the
    // config keyword; `dialect()` names the engine. Handing airlayer the
    // keyword is why a DuckDB view compiled as ClickHouse: `from_str`
    // cannot classify "airhouse_managed", so the datasource is dropped
    // from the dialect map and silently inherits whichever dialect
    // config.yml happens to list first.
    use oxy_config::model::{AirhouseManaged, Database, DatabaseType};

    let db = Database {
        name: "july_airhouse".to_string(),
        database_type: DatabaseType::AirhouseManaged(AirhouseManaged {}),
    };

    assert_eq!(db.database_type.to_string(), "airhouse_managed");
    assert_eq!(db.dialect(), "duckdb");
    // Deliberately NOT asserting that airlayer cannot parse the raw keyword.
    // oxy-hq/airlayer#93 teaches it exactly that, so the assertion would be
    // a tripwire that fires on the pin-bump PR -- the change least equipped
    // to interpret it, and the one where `dialect()` is still correct
    // anyway. What matters is the mapping below, which survives the bump.
    assert_eq!(
        oxy_airlayer_compat::Dialect::from_str(&db.dialect()),
        Some(oxy_airlayer_compat::Dialect::DuckDB),
        "dialect() must land on the engine airhouse actually speaks"
    );
}
