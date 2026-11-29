//! `execute_query`'s contract over one statement that returns rows: the row
//! count, a sample and per-column stats, each its own request wrapping the SQL
//! as a subquery (`SELECT … FROM ({sql})`). Shared by `execute_query` and the
//! read-only path, which differ only in the [`Access`] every request carries.

use serde_json::Value;

use agentic_core::result::{CellValue, QueryResult, QueryRow};

use super::{
    Access, ChResponse, ClickHouseConnector, TypeCategory, clickhouse_type_category, json_to_cell,
};
use crate::connector::{ColumnStats, ConnectorError, ExecutionResult, ResultSummary};

impl ClickHouseConnector {
    /// Count, sample and stats for `sql`, a single statement that returns
    /// rows. Every request carries `access`'s settings.
    pub(super) async fn sample(
        &self,
        sql: &str,
        sample_limit: u64,
        access: Access,
    ) -> Result<ExecutionResult, ConnectorError> {
        let count_sql = format!("SELECT count() FROM ({sql})");
        let count: ChResponse = self.sample_query(&count_sql, access).await?;
        let total_row_count = cell_u64(count.data.first().and_then(|r| r.first())).unwrap_or(0);

        let sample_sql = format!("SELECT * FROM ({sql}) LIMIT {sample_limit}");
        let sample: ChResponse = self.sample_query(&sample_sql, access).await?;
        let column_names: Vec<String> = sample.meta.iter().map(|m| m.name.clone()).collect();
        let column_types: Vec<Option<String>> =
            sample.meta.iter().map(|m| m.r#type.clone()).collect();
        let rows = sample_rows(&sample, column_names.len());

        let mut columns = Vec::with_capacity(column_names.len());
        for (name, col_type) in column_names.iter().zip(&column_types) {
            columns.push(
                self.column_stats(sql, name, col_type.as_deref(), access)
                    .await?,
            );
        }

        let truncated = (rows.len() as u64) < total_row_count;
        Ok(ExecutionResult {
            result: QueryResult {
                columns: column_names,
                rows,
                total_row_count,
                truncated,
            },
            summary: ResultSummary {
                row_count: total_row_count,
                columns,
            },
        })
    }

    async fn column_stats(
        &self,
        sql: &str,
        col: &str,
        col_type: Option<&str>,
        access: Access,
    ) -> Result<ColumnStats, ConnectorError> {
        let stats_sql = stats_sql(sql, col, col_type.unwrap_or(""));
        let resp: ChResponse = self.sample_query(&stats_sql, access).await?;
        let row = resp.data.first();
        let at = |i: usize| row.and_then(|r| r.get(i));
        let cell = |i: usize| at(i).map(json_to_cell).unwrap_or(CellValue::Null);
        Ok(ColumnStats {
            name: col.to_string(),
            data_type: col_type.map(str::to_string),
            null_count: cell_u64(at(0)).unwrap_or(0),
            distinct_count: Some(cell_u64(at(1)).unwrap_or(0)),
            min: Some(cell(2)),
            max: Some(cell(3)),
            mean: cell_f64(at(4)),
            std_dev: cell_f64(at(5)),
        })
    }
}

/// One column's stats over `sql`.
///
/// `toFloat64OrNull` only accepts `String` in ClickHouse, so the mean and
/// standard deviation are routed by type: a numeric column directly (`avg` and
/// `stddevPop` skip NULLs), a string column through `toFloat64OrNull` so a
/// non-numeric value becomes NULL, anything else (dates, UUIDs, …) NULL.
fn stats_sql(sql: &str, col: &str, col_type: &str) -> String {
    let quoted = quote_identifier(col);
    let (avg_expr, sd_expr) = match clickhouse_type_category(col_type) {
        TypeCategory::Numeric => (format!("avg({quoted})"), format!("stddevPop({quoted})")),
        TypeCategory::String => (
            format!("avg(toFloat64OrNull({quoted}))"),
            format!("stddevPop(toFloat64OrNull({quoted}))"),
        ),
        TypeCategory::Other => (
            "CAST(NULL AS Nullable(Float64))".to_string(),
            "CAST(NULL AS Nullable(Float64))".to_string(),
        ),
    };
    format!(
        "SELECT \
            countIf(isNull({quoted})) AS nc, \
            uniqExact({quoted}) AS dc, \
            toString(min({quoted})) AS mn, \
            toString(max({quoted})) AS mx, \
            {avg_expr} AS avg_v, \
            {sd_expr} AS sd_v \
         FROM ({sql})"
    )
}

/// `col` as a double-quoted identifier. ClickHouse reads backslash escapes
/// inside one, so the backslash is escaped before the quote: escaping only
/// the quote would let a name ending in `\` close the identifier early, and
/// the rest of the name (the model picks it, as an alias) would run as SQL.
fn quote_identifier(col: &str) -> String {
    format!("\"{}\"", col.replace('\\', "\\\\").replace('"', "\\\""))
}

fn sample_rows(resp: &ChResponse, col_count: usize) -> Vec<QueryRow> {
    resp.data
        .iter()
        .map(|row| {
            QueryRow(
                (0..col_count)
                    .map(|i| row.get(i).map(json_to_cell).unwrap_or(CellValue::Null))
                    .collect(),
            )
        })
        .collect()
}

/// A count cell: JSONCompact writes a 64-bit integer as a string by default.
fn cell_u64(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn cell_f64(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name ending in a backslash cannot close the identifier: the stats
    /// query keeps the whole name inside one quoted identifier.
    #[test]
    fn a_column_name_cannot_escape_its_identifier() {
        assert_eq!(quote_identifier("plain"), r#""plain""#);
        assert_eq!(quote_identifier(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_identifier(r"a\"), r#""a\\""#);
        let name = r#"x\") AS nc FROM (SELECT 1 SETTINGS readonly = 0) --"#;
        assert_eq!(
            quote_identifier(name),
            r#""x\\\") AS nc FROM (SELECT 1 SETTINGS readonly = 0) --""#
        );
    }
}
