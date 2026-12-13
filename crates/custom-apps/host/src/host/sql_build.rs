//! The SQL the host builds for `ctx.warehouse` inserts and upserts: identifier
//! quoting, value literals and the statement itself, spelled for the engine.

use agentic_connector::{DatabaseConnector, SqlDialect, StringLiteral};

/// Build an `INSERT INTO table (cols) VALUES (...), (...)` statement from
/// `{ table, rows: [{col: value, ...}, ...], conflictColumns?: [...] }`.
/// `upsert` additionally appends `ON CONFLICT (conflictColumns) DO UPDATE SET
/// col = EXCLUDED.col` for every non-key column — the Postgres/DuckDB
/// upsert syntax, which covers the destinations this is scoped to (§11.3).
/// [`upsert_support::check`] refuses the others by name before this is sent.
///
/// `dialect` decides how identifiers are quoted and `strings` how values are
/// escaped; [`engine_spelling`] picks both for the connector the statement is
/// sent to.
pub(super) fn build_insert_sql(
    payload: &serde_json::Value,
    upsert: bool,
    dialect: SqlDialect,
    strings: StringLiteral,
) -> Result<String, String> {
    let table = payload
        .get("table")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "`table` is required".to_string())?;
    let quote_ident = identifier_quoter(dialect);
    let (columns, values) = columns_and_values_with(payload, quote_ident, strings)?;
    let mut sql = format!("INSERT INTO {} {values}", quote_ident(table));

    if upsert {
        let conflict_columns: Vec<String> = payload
            .get("conflictColumns")
            .and_then(|v| v.as_array())
            .map(|cols| {
                cols.iter()
                    .filter_map(|c| c.as_str().map(quote_ident))
                    .collect()
            })
            .unwrap_or_default();
        if conflict_columns.is_empty() {
            return Err("warehouse.upsert: `conflictColumns` must be a non-empty array".into());
        }
        let conflict_set: std::collections::HashSet<&str> = payload["conflictColumns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str())
            .collect();
        let update_assignments: Vec<String> = columns
            .iter()
            .filter(|c| !conflict_set.contains(c.as_str()))
            .map(|c| {
                let q = quote_ident(c);
                format!("{q} = EXCLUDED.{q}")
            })
            .collect();
        sql.push_str(&format!(" ON CONFLICT ({}) ", conflict_columns.join(", ")));
        if update_assignments.is_empty() {
            sql.push_str("DO NOTHING");
        } else {
            sql.push_str(&format!("DO UPDATE SET {}", update_assignments.join(", ")));
        }
    }

    Ok(sql)
}

/// `(col, …) VALUES (…), (…)` from `payload.rows`, a non-empty array of objects
/// that all carry the first row's columns. Returns the column names too, for
/// callers that build more around them (`upsert`'s conflict clause).
///
/// For Airhouse, which is DuckDB: double-quoted identifiers, and a literal in
/// which `''` is the only escape.
pub(super) fn columns_and_values(
    payload: &serde_json::Value,
) -> Result<(Vec<String>, String), String> {
    columns_and_values_with(payload, quote_ident, StringLiteral::Standard)
}

/// [`columns_and_values`], quoting columns with `quote_ident` and writing
/// values as `strings` says the destination reads them.
pub(super) fn columns_and_values_with(
    payload: &serde_json::Value,
    quote_ident: fn(&str) -> String,
    strings: StringLiteral,
) -> Result<(Vec<String>, String), String> {
    let rows = payload
        .get("rows")
        .and_then(|v| v.as_array())
        .filter(|rows| !rows.is_empty())
        .ok_or_else(|| "`rows` must be a non-empty array".to_string())?;
    let first = rows[0]
        .as_object()
        .ok_or_else(|| "each row must be an object".to_string())?;
    let columns: Vec<String> = first.keys().cloned().collect();

    let mut values_sql = Vec::with_capacity(rows.len());
    for row in rows {
        let obj = row
            .as_object()
            .ok_or_else(|| "each row must be an object".to_string())?;
        let mut literals = Vec::with_capacity(columns.len());
        for col in &columns {
            let value = obj
                .get(col)
                .ok_or_else(|| format!("row missing column '{col}'"))?;
            literals.push(json_value_to_sql_literal(value, strings));
        }
        values_sql.push(format!("({})", literals.join(", ")));
    }
    let quoted_columns: Vec<String> = columns.iter().map(|c| quote_ident(c)).collect();
    let values = format!(
        "({}) VALUES {}",
        quoted_columns.join(", "),
        values_sql.join(", ")
    );
    Ok((columns, values))
}

/// Double-quote an identifier, escaping embedded `"` (Postgres/DuckDB/
/// ANSI-style quoting — the destinations `ctx.warehouse` targets).
pub(super) fn quote_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

/// Backquote an identifier, escaping embedded backquotes: BigQuery and MySQL
/// read a double-quoted word as a string.
pub(super) fn backquote_ident(ident: &str) -> String {
    format!("`{}`", ident.replace('`', "``"))
}

/// Whether `dialect` quotes identifiers with backquotes rather than `"`.
pub(super) fn backquotes_identifiers(dialect: SqlDialect) -> bool {
    dialect == SqlDialect::BigQuery || dialect == SqlDialect::MYSQL
}

/// How `dialect` quotes an identifier the host builds into SQL.
pub(super) fn identifier_quoter(dialect: SqlDialect) -> fn(&str) -> String {
    if backquotes_identifiers(dialect) {
        backquote_ident
    } else {
        quote_ident
    }
}

/// How the statement the host builds must be spelled for `connector`.
///
/// Identifiers keep the double quotes production has always sent, and follow
/// the engine only outside it. Values always follow the engine: a row is
/// whatever the function was handed, often by an end user, and an engine that
/// reads a backslash inside a literal would otherwise let one value end its
/// literal and be read as the rest of the row.
pub(super) fn engine_spelling(
    is_production: bool,
    connector: &dyn DatabaseConnector,
) -> (SqlDialect, StringLiteral) {
    let dialect = connector.dialect();
    let idents = if !is_production && backquotes_identifiers(dialect) {
        dialect
    } else {
        SqlDialect::Postgres
    };
    (idents, connector.string_literal())
}

/// Render a JSON value as a SQL literal. Strings are escaped as `strings` says
/// the destination reads them; objects/arrays are serialized to a JSON string
/// literal (for `jsonb`-typed columns) and escaped the same way, so the engine
/// reads back the JSON text that was serialized.
pub(super) fn json_value_to_sql_literal(
    value: &serde_json::Value,
    strings: StringLiteral,
) -> String {
    match value {
        serde_json::Value::Null => "NULL".to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => strings.quote(s),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            strings.quote(&value.to_string())
        }
    }
}
