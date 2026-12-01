//! The chunked writer must produce the Parquet the single-`VALUES` writer did:
//! same column types, same rows, same order. The old writer is kept here, as it
//! was, as the reference.

use std::path::Path;

use agentic_core::result::{CellValue, QueryResult, QueryRow};

use super::*;

/// The writer this module replaced, verbatim in behaviour: every row as one
/// `VALUES` statement.
fn reference_write(result: &QueryResult, path: &Path) {
    let conn = duckdb::Connection::open_in_memory().expect("duckdb opens");
    let cols: Vec<String> = result
        .columns
        .iter()
        .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
        .collect();
    let rows: Vec<String> = result
        .rows
        .iter()
        .map(|row| {
            let cells: Vec<String> = row.0.iter().map(literal).collect();
            format!("({})", cells.join(", "))
        })
        .collect();
    conn.execute_batch(&format!(
        "COPY (SELECT * FROM (VALUES {}) AS t({})) TO '{}' (FORMAT PARQUET)",
        rows.join(", "),
        cols.join(", "),
        path.to_str().unwrap().replace('\'', "''"),
    ))
    .expect("reference write");
}

/// `(column, type)` and every row as text, in file order.
fn read_back(path: &Path) -> (Vec<(String, String)>, Vec<Vec<Option<String>>>) {
    let conn = duckdb::Connection::open_in_memory().expect("duckdb opens");
    let file = path.to_str().unwrap().replace('\'', "''");
    let mut stmt = conn
        .prepare(&format!("DESCRIBE SELECT * FROM read_parquet('{file}')"))
        .unwrap();
    let schema: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let as_text: Vec<String> = schema
        .iter()
        .map(|(c, _)| format!("CAST(\"{}\" AS VARCHAR)", c.replace('"', "\"\"")))
        .collect();
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {} FROM read_parquet('{file}')",
            as_text.join(", ")
        ))
        .unwrap();
    let width = schema.len();
    let rows = stmt
        .query_map([], |r| {
            (0..width).map(|i| r.get::<_, Option<String>>(i)).collect()
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    (schema, rows)
}

fn result(columns: &[&str], rows: Vec<Vec<CellValue>>) -> QueryResult {
    let rows: Vec<QueryRow> = rows.into_iter().map(QueryRow).collect();
    QueryResult {
        columns: columns.iter().map(|c| c.to_string()).collect(),
        total_row_count: rows.len() as u64,
        rows,
        truncated: false,
    }
}

fn text(s: &str) -> CellValue {
    CellValue::Text(s.to_string())
}

fn num(n: f64) -> CellValue {
    CellValue::Number(n)
}

/// Write `r` both ways and require the same schema and rows.
fn assert_same_as_reference(r: &QueryResult) {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old.parquet");
    let new = dir.path().join("new.parquet");
    reference_write(r, &old);
    assert!(write_result_to_parquet(r, &new).expect("chunked write"));
    let (old_schema, old_rows) = read_back(&old);
    let (new_schema, new_rows) = read_back(&new);
    assert_eq!(
        new_schema, old_schema,
        "column types differ from the single-VALUES writer"
    );
    assert_eq!(
        new_rows, old_rows,
        "rows differ from the single-VALUES writer"
    );
}

#[test]
fn mixed_shapes_come_out_typed_as_before() {
    assert_same_as_reference(&result(
        &["bucket", "count", "revenue", "ratio", "note", "empty"],
        vec![
            vec![
                text("2024-01-01"),
                num(3.0),
                num(10.5),
                num(0.125),
                text("it's"),
                CellValue::Null,
            ],
            vec![
                text("2024-01-02"),
                num(-7.0),
                num(1234567.25),
                num(f64::NAN),
                CellValue::Null,
                CellValue::Null,
            ],
            vec![
                CellValue::Null,
                num(0.0),
                num(2.0),
                num(1.0),
                text("plain"),
                CellValue::Null,
            ],
        ],
    ));
}

#[test]
fn integers_past_i32_widen_as_before() {
    assert_same_as_reference(&result(
        &["small", "big", "negative_big"],
        vec![
            vec![num(1.0), num(3_000_000_000.0), num(-2_147_483_648.0)],
            vec![
                num(2.0),
                num(9_007_199_254_740_991.0),
                num(-3_000_000_000.0),
            ],
        ],
    ));
}

#[test]
fn quotes_in_values_and_column_names_survive() {
    assert_same_as_reference(&result(
        &["it\"s", "o'clock"],
        vec![vec![text("a 'quoted' value"), text("\"double\"")]],
    ));
}

/// More rows than one chunk, with the widest decimal and the only integer past
/// `i32` in the LAST chunk: the types must come from every row, not the first
/// chunk.
#[test]
fn types_come_from_every_row_not_the_first_chunk() {
    let n = CHUNK_ROWS * 2 + 17;
    let rows: Vec<Vec<CellValue>> = (0..n)
        .map(|i| {
            let last = i == n - 1;
            vec![
                num(i as f64),
                if last { num(123456.789) } else { num(1.5) },
                if last { num(5_000_000_000.0) } else { num(2.0) },
            ]
        })
        .collect();
    assert_same_as_reference(&result(&["id", "amount", "wide"], rows));
}

#[test]
fn an_empty_result_writes_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("none.parquet");
    let empty = result(&["a"], vec![]);
    assert!(!write_result_to_parquet(&empty, &path).unwrap());
    assert!(!path.exists());
}
