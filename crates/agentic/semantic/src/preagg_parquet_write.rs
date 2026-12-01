//! Write a pulled rollup to Parquet without holding it in memory several times
//! over.
//!
//! # Why this is not one `VALUES` statement any more
//!
//! The first writer rendered every row as a SQL literal tuple, joined them into
//! one `COPY (SELECT * FROM (VALUES …)) TO …` string and handed that to DuckDB.
//! At the pull's ceiling (`oxy_preagg::warehouse::PULL_ROLLUP_ROW_LIMIT`, 500k
//! rows) that is the result, a `Vec<String>` of rendered rows, their join, the
//! formatted statement, and DuckDB's parse of it (an expression node per cell)
//! live at once: several times the rollup's size. Staging's worker was
//! OOMKilled at 2Gi mid-rebuild on 2026-11-30 (1.85 GiB resident, the rebuild
//! the only work in flight), after the rebuild-concurrency cap had already
//! brought it down to two rebuilds at a time.
//!
//! # What it does instead, and why the output does not change
//!
//! Rollups are served from these files and the served SQL depends on their
//! column types (`preagg_equivalence_tests` documents a case where it broke on
//! exactly that), so the file must come out typed as the single `VALUES` typed
//! it. Those types are DuckDB's unification of each column's literals, and it
//! depends only on a column's extreme literals: whether it holds text, its
//! largest and smallest integers, and its decimals with the most integer digits
//! and the most fractional digits. So:
//!
//! 1. per column, pick those representative literals ([`Representatives`]);
//! 2. let DuckDB type them, in a `VALUES` of at most five rows
//!    ([`column_types`]): the same unification, over a handful of literals;
//! 3. create the table with those types and `INSERT … VALUES` the rows
//!    [`CHUNK_ROWS`] at a time, each literal rendered as before
//!    ([`literal`]), so each value is cast to its column exactly as the single
//!    `VALUES` cast it;
//! 4. `COPY` the table to Parquet.
//!
//! Peak memory is the pulled result plus one chunk and DuckDB's columnar copy,
//! instead of several renderings of the whole rollup.

use std::path::Path;

use agentic_core::result::{CellValue, QueryResult};

use crate::error::SemanticError;

/// Rows rendered and inserted per statement: small enough that a chunk's SQL
/// and parse are a few MB, large enough that a 500k-row rollup is 250
/// statements.
pub(crate) const CHUNK_ROWS: usize = 2_000;

/// Write `result` to a Parquet file at `path`; `false`, and no file, when it
/// has no rows.
pub fn write_result_to_parquet(result: &QueryResult, path: &Path) -> Result<bool, SemanticError> {
    if result.rows.is_empty() {
        tracing::warn!(
            "pull_rollup: no rows to write to {}, skipping",
            path.display()
        );
        return Ok(false);
    }
    let path_str = path
        .to_str()
        .ok_or_else(|| SemanticError::Runtime("non-UTF8 parquet path".into()))?;
    let conn = oxy_duckdb_limits::open_in_memory_transient()
        .map_err(|e| runtime("DuckDB open failed for parquet write", e))?;

    let columns = quoted_columns(result);
    let types = column_types(&conn, result, &columns)?;
    let defs: Vec<String> = columns
        .iter()
        .zip(&types)
        .map(|(name, ty)| format!("{name} {ty}"))
        .collect();
    conn.execute_batch(&format!("CREATE TABLE t ({})", defs.join(", ")))
        .map_err(|e| runtime("parquet write failed creating its table", e))?;

    for chunk in result.rows.chunks(CHUNK_ROWS) {
        let rows: Vec<String> = chunk.iter().map(|row| tuple(&row.0)).collect();
        conn.execute_batch(&format!("INSERT INTO t VALUES {}", rows.join(", ")))
            .map_err(|e| runtime("parquet write failed", e))?;
    }

    conn.execute_batch(&format!(
        "COPY t TO '{}' (FORMAT PARQUET)",
        path_str.replace('\'', "''")
    ))
    .map_err(|e| runtime("parquet write failed", e))?;
    Ok(true)
}

/// A cell as the SQL literal the writer has always used. NaN and infinities
/// are not valid SQL literals and become NULL.
pub(crate) fn literal(cell: &CellValue) -> String {
    match cell {
        CellValue::Text(s) => format!("'{}'", s.replace('\'', "''")),
        CellValue::Number(n) if n.is_finite() => n.to_string(),
        CellValue::Number(_) | CellValue::Null => "NULL".into(),
    }
}

fn tuple(cells: &[CellValue]) -> String {
    let rendered: Vec<String> = cells.iter().map(literal).collect();
    format!("({})", rendered.join(", "))
}

fn quoted_columns(result: &QueryResult) -> Vec<String> {
    result
        .columns
        .iter()
        .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
        .collect()
}

fn runtime(what: &str, e: duckdb::Error) -> SemanticError {
    SemanticError::Runtime(format!("{what}: {e}"))
}

/// The literals of one column that decide its unified type.
#[derive(Default)]
struct Representatives {
    text: Option<String>,
    max_int: Option<(f64, String)>,
    min_int: Option<(f64, String)>,
    widest_int_part: Option<(usize, String)>,
    widest_scale: Option<(usize, String)>,
}

impl Representatives {
    fn see(&mut self, cell: &CellValue) {
        match cell {
            CellValue::Text(_) if self.text.is_none() => self.text = Some(literal(cell)),
            CellValue::Number(n) if n.is_finite() => {
                let lit = n.to_string();
                match lit.split_once('.') {
                    None => self.see_integer(*n, &lit),
                    Some((int_part, frac)) => {
                        let digits = int_part.trim_start_matches('-').len();
                        self.see_decimal(digits, frac.len(), &lit);
                    }
                }
            }
            _ => {}
        }
    }

    /// An integer literal: its type is decided by the column's extremes.
    fn see_integer(&mut self, n: f64, lit: &str) {
        if self.max_int.as_ref().is_none_or(|(m, _)| n > *m) {
            self.max_int = Some((n, lit.to_string()));
        }
        if self.min_int.as_ref().is_none_or(|(m, _)| n < *m) {
            self.min_int = Some((n, lit.to_string()));
        }
    }

    /// A decimal literal: the unified DECIMAL takes the widest integer part and
    /// the widest scale, which can come from different literals.
    fn see_decimal(&mut self, int_digits: usize, scale: usize, lit: &str) {
        if self
            .widest_int_part
            .as_ref()
            .is_none_or(|(d, _)| int_digits > *d)
        {
            self.widest_int_part = Some((int_digits, lit.to_string()));
        }
        if self.widest_scale.as_ref().is_none_or(|(s, _)| scale > *s) {
            self.widest_scale = Some((scale, lit.to_string()));
        }
    }

    fn literals(self) -> Vec<String> {
        [
            self.text,
            self.max_int.map(|(_, l)| l),
            self.min_int.map(|(_, l)| l),
            self.widest_int_part.map(|(_, l)| l),
            self.widest_scale.map(|(_, l)| l),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// Each column's type, as DuckDB unifies its literals: a `VALUES` of each
/// column's representatives, padded with NULL, which unification ignores (a
/// column of only NULLs types as DuckDB types one, as before).
fn column_types(
    conn: &duckdb::Connection,
    result: &QueryResult,
    columns: &[String],
) -> Result<Vec<String>, SemanticError> {
    let width = columns.len();
    let mut reps: Vec<Representatives> = (0..width).map(|_| Representatives::default()).collect();
    for row in &result.rows {
        for (rep, cell) in reps.iter_mut().zip(&row.0) {
            rep.see(cell);
        }
    }
    let per_column: Vec<Vec<String>> = reps.into_iter().map(Representatives::literals).collect();
    let height = per_column.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let rows: Vec<String> = (0..height)
        .map(|i| {
            let cells: Vec<&str> = per_column
                .iter()
                .map(|lits| lits.get(i).map_or("NULL", String::as_str))
                .collect();
            format!("({})", cells.join(", "))
        })
        .collect();
    let sql = format!(
        "DESCRIBE SELECT * FROM (VALUES {}) AS t({})",
        rows.join(", "),
        columns.join(", ")
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| runtime("parquet write failed typing its columns", e))?;
    let types = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| runtime("parquet write failed typing its columns", e))?
        .collect::<Result<Vec<String>, _>>()
        .map_err(|e| runtime("parquet write failed typing its columns", e))?;
    if types.len() != width {
        return Err(SemanticError::Runtime(format!(
            "parquet write typed {} of {width} columns",
            types.len()
        )));
    }
    Ok(types)
}

#[cfg(test)]
#[path = "preagg_parquet_write_tests.rs"]
mod tests;
