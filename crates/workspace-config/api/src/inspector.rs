//! Fast schema/table discovery for the onboarding flow.
//!
//! Unlike `SchemaLoader::load_schema`, which fetches every column for every
//! table (and then writes thousands of `.dimension.yml` files), the inspector
//! issues a single GROUP-BY query per database to return just
//! `{ schema, table, column_count }`. This is cheap enough to surface to the
//! user immediately so they can pick which tables to actually sync. Full
//! column metadata is loaded later, scoped to selected tables only.
//!
//! Snowflake is the worst offender today: 243 schemas → 243
//! `INFORMATION_SCHEMA.COLUMNS` queries (capped at concurrency 10), which
//! takes 5+ minutes. With this module it's a single query.
//!
//! Moved here from `oxy_config_loader::semantic::inspector` in domain S7 (F8): it connects
//! through the workspace SQL port (`oxy_workspace_request::WorkspaceSql`)
//! instead of `oxy`'s legacy connector, and reads typed rows by column name.
//! Its quoting rules are `oxy_config::sql_quoting`'s.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use agentic_core::connector::DatabaseConnector;
use agentic_core::result::{TypedRowStream, TypedValue, truncation_flag_set};
use futures::TryStreamExt;
use oxy_config::model::{Database, DatabaseType, SnowflakeAuthType};
use oxy_config::sql_quoting::{bigquery_configured_scope, bigquery_dataset, sql_string_literal};
use oxy_shared::errors::OxyError;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DiscoveredTable {
    pub name: String,
    pub column_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DiscoveredSchema {
    pub schema: String,
    pub tables: Vec<DiscoveredTable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InspectionResult {
    pub schemas: Vec<DiscoveredSchema>,
    pub schema_count: u32,
    pub table_count: u32,
    pub elapsed_ms: u64,
}

/// Schema-only summary for the fast "schema-first" discovery flow. Returns
/// just schema names + per-schema table counts — no per-table column counts,
/// so the query is a simple `COUNT(*)` over `INFORMATION_SCHEMA.TABLES`
/// rather than a grouped scan of every column.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SchemaSummary {
    pub schema: String,
    pub table_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SchemaListResult {
    pub schemas: Vec<SchemaSummary>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SchemaTablesResult {
    pub schema: String,
    pub tables: Vec<DiscoveredTable>,
    pub elapsed_ms: u64,
}

/// Streaming progress events for the inspect SSE endpoint. Mirrors the shape
/// of `ConnectionTestEvent` so the frontend can use the same handling pattern.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InspectEvent {
    Progress { message: String },
    Complete { result: InspectionResult },
    Error { message: String },
}

/// Who may be inspected, checked before any connection is opened.
///
/// - **airhouse_managed:** this entry point inspects as the system, and an
///   `airhouse_managed` database needs the caller's per-user identity, which
///   the workspace SQL port would otherwise mint a role for.
/// - **Snowflake with `private_key_path`:** the key is a file in the working
///   copy, which no deployed node holds (the Factory is scaled to zero), and
///   the workspace SQL port does not read it.
pub(crate) fn refuse_before_connect(database: &Database, operation: &str) -> Result<(), OxyError> {
    match &database.database_type {
        DatabaseType::AirhouseManaged(_) => Err(OxyError::ConfigurationError(format!(
            "{operation} of airhouse_managed databases is not supported here — \
             this entry point doesn't carry the per-user identity that the \
             credential broker needs. Run the equivalent action inside an \
             `oxy serve` session (the IDE Database panel and agent runs \
             both work)."
        ))),
        DatabaseType::Snowflake(sf)
            if matches!(sf.auth_type, SnowflakeAuthType::PrivateKey { .. }) =>
        {
            Err(OxyError::ConfigurationError(format!(
                "{operation} of '{}' (snowflake): private-key-file auth \
                 (`private_key_path`) is not supported; hold the key in a secret with \
                 `private_key_var`",
                database.name
            )))
        }
        _ => Ok(()),
    }
}

/// A catalog query's answer: its column names and every row.
pub(crate) struct Rows {
    pub(crate) columns: Vec<String>,
    pub(crate) rows: Vec<Vec<TypedValue>>,
}

/// Run one catalog query as ONE statement, read to the end.
///
/// `execute_query_full_untyped`, not `execute_query`: the latter adds a row
/// count and per-column statistics (two to five statements per query; on
/// Snowflake a second `INFORMATION_SCHEMA` scan, which is what this module
/// exists to avoid), and on ClickHouse its count and sample are separate
/// statements that can disagree. This is the legacy connector's single
/// statement, with no sampling and no stats.
pub(crate) async fn run(connector: &dyn DatabaseConnector, sql: &str) -> Result<Rows, OxyError> {
    let stream = connector
        .execute_query_full_untyped(sql)
        .await
        .map_err(|e| OxyError::DBError(e.to_string()))?;
    collect(stream).await
}

/// Every row of `stream`. A stream its producer stopped early (the
/// connector's memory backstop) is an error: a short schema or table list
/// would read as the warehouse's whole contents.
pub(crate) async fn collect(stream: TypedRowStream) -> Result<Rows, OxyError> {
    let columns = stream.columns.iter().map(|c| c.name.clone()).collect();
    let truncated = stream.truncated.clone();
    let rows: Vec<Vec<TypedValue>> = stream
        .rows
        .try_collect()
        .await
        .map_err(|e| OxyError::DBError(e.to_string()))?;
    if truncation_flag_set(&truncated) {
        return Err(OxyError::RuntimeError(format!(
            "the catalog query stopped after {} rows at the connector's result cap; \
             refusing a partial list",
            rows.len()
        )));
    }
    Ok(Rows { columns, rows })
}

/// The index of the column named any of `names`, ignoring case (Snowflake
/// answers `TABLE_SCHEMA`, the others `table_schema`).
pub(crate) fn column(result: &Rows, names: &[&str]) -> Result<usize, OxyError> {
    result
        .columns
        .iter()
        .position(|c| names.iter().any(|n| c.eq_ignore_ascii_case(n)))
        .ok_or_else(|| {
            OxyError::RuntimeError(format!(
                "Failed to parse inspect results: no `{}` column in {:?}",
                names[0], result.columns
            ))
        })
}

pub(crate) fn text(cell: &TypedValue, what: &str) -> Result<String, OxyError> {
    match cell {
        TypedValue::Text(s) => Ok(s.clone()),
        other => Err(OxyError::RuntimeError(format!(
            "Failed to parse inspect results: `{what}` is {other:?}, not text"
        ))),
    }
}

/// A count, as any engine returns one: a 32- or 64-bit integer, a whole
/// float, a `DECIMAL`, or text spelling either (`"12"`, `"12.000"`; an untyped
/// stream answers every column as text).
pub(crate) fn count(cell: &TypedValue, what: &str) -> Result<i64, OxyError> {
    let whole = |f: f64| (f.is_finite() && f.fract() == 0.0).then_some(f as i64);
    let from_text = |s: &str| {
        let s = s.trim();
        s.parse::<i64>()
            .ok()
            .or_else(|| s.parse::<f64>().ok().and_then(whole))
    };
    let n = match cell {
        TypedValue::Int32(n) => Some(i64::from(*n)),
        TypedValue::Int64(n) => Some(*n),
        TypedValue::Float64(f) => whole(*f),
        TypedValue::Decimal(s) | TypedValue::Text(s) => from_text(s),
        _ => None,
    };
    n.ok_or_else(|| {
        OxyError::RuntimeError(format!(
            "Failed to parse inspect results: `{what}` is {cell:?}, not a count"
        ))
    })
}

const SCHEMA: &[&str] = &["schema", "table_schema"];
const TABLE: &[&str] = &["table", "table_name"];
const COLUMN_COUNT: &[&str] = &["column_count"];
const TABLE_COUNT: &[&str] = &["table_count"];

/// `(schema, table, column_count)` rows.
fn inspect_rows(result: &Rows) -> Result<Vec<(String, String, i64)>, OxyError> {
    let (s, t, c) = (
        column(result, SCHEMA)?,
        column(result, TABLE)?,
        column(result, COLUMN_COUNT)?,
    );
    result
        .rows
        .iter()
        .map(|r| {
            Ok((
                text(&r[s], "schema")?,
                text(&r[t], "table")?,
                count(&r[c], "column_count")?,
            ))
        })
        .collect()
}

/// `(schema, table_count)` rows.
fn schema_summary_rows(result: &Rows) -> Result<Vec<(String, i64)>, OxyError> {
    let (s, c) = (column(result, SCHEMA)?, column(result, TABLE_COUNT)?);
    result
        .rows
        .iter()
        .map(|r| Ok((text(&r[s], "schema")?, count(&r[c], "table_count")?)))
        .collect()
}

/// `(table, column_count)` rows.
fn table_summary_rows(result: &Rows) -> Result<Vec<(String, i64)>, OxyError> {
    let (t, c) = (column(result, TABLE)?, column(result, COLUMN_COUNT)?);
    result
        .rows
        .iter()
        .map(|r| Ok((text(&r[t], "table")?, count(&r[c], "column_count")?)))
        .collect()
}

/// Inspect a database for its schemas and tables (with per-table column
/// counts). Emits one `Progress` event before the query, then returns the
/// aggregated result.
///
/// `connect` opens the database (the handler passes the workspace SQL port's
/// `connect`); it is called only once `refuse_before_connect` has passed.
pub async fn inspect_database<C, F>(
    database: &Database,
    connect: C,
    progress_tx: Option<mpsc::Sender<InspectEvent>>,
) -> Result<InspectionResult, OxyError>
where
    C: FnOnce() -> F,
    F: Future<Output = Result<Arc<dyn DatabaseConnector>, OxyError>>,
{
    refuse_before_connect(database, "Schema inspection")?;
    let start = Instant::now();
    let connector = connect().await?;

    if let Some(tx) = &progress_tx {
        let _ = tx
            .send(InspectEvent::Progress {
                message: format!("Discovering schemas and tables for {}...", database.name),
            })
            .await;
    }

    let queries = build_inspect_queries(database)?;
    if queries.is_empty() {
        return Err(OxyError::ConfigurationError(format!(
            "Cannot inspect {}: no datasets are configured. \
             For BigQuery, add at least one `dataset` or `datasets` entry in config.yml.",
            database.name
        )));
    }

    let mut by_schema: HashMap<String, Vec<DiscoveredTable>> = HashMap::new();
    for query in queries {
        tracing::debug!("Running inspect query: {}", query);
        let result = run(connector.as_ref(), &query).await?;
        for (schema, table, column_count) in inspect_rows(&result)? {
            by_schema.entry(schema).or_default().push(DiscoveredTable {
                name: table,
                column_count: column_count.max(0) as u32,
            });
        }
    }

    let mut schemas: Vec<DiscoveredSchema> = by_schema
        .into_iter()
        .map(|(schema, mut tables)| {
            tables.sort_by(|a, b| a.name.cmp(&b.name));
            DiscoveredSchema { schema, tables }
        })
        .collect();
    schemas.sort_by(|a, b| a.schema.cmp(&b.schema));

    let table_count: u32 = schemas.iter().map(|s| s.tables.len() as u32).sum();
    Ok(InspectionResult {
        schema_count: schemas.len() as u32,
        table_count,
        schemas,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

/// Fast schema-only discovery: returns `[{schema, table_count}]` via a single
/// `INFORMATION_SCHEMA.TABLES` scan per database. Used by the onboarding
/// table picker so the user can expand one schema at a time instead of
/// waiting for the whole warehouse to inspect.
pub async fn inspect_schemas<C, F>(
    database: &Database,
    connect: C,
) -> Result<SchemaListResult, OxyError>
where
    C: FnOnce() -> F,
    F: Future<Output = Result<Arc<dyn DatabaseConnector>, OxyError>>,
{
    refuse_before_connect(database, "Schema inspection")?;
    let start = Instant::now();
    let connector = connect().await?;

    let queries = build_schema_summary_queries(database)?;
    if queries.is_empty() {
        return Err(OxyError::ConfigurationError(format!(
            "Cannot inspect {}: no datasets are configured.",
            database.name
        )));
    }

    let mut by_schema: HashMap<String, i64> = HashMap::new();
    for query in queries {
        tracing::debug!("Running schema summary query: {}", query);
        let result = run(connector.as_ref(), &query).await?;
        for (schema, table_count) in schema_summary_rows(&result)? {
            *by_schema.entry(schema).or_default() += table_count;
        }
    }

    let mut schemas: Vec<SchemaSummary> = by_schema
        .into_iter()
        .map(|(schema, table_count)| SchemaSummary {
            schema,
            table_count: table_count.max(0) as u32,
        })
        .collect();
    schemas.sort_by(|a, b| a.schema.cmp(&b.schema));

    Ok(SchemaListResult {
        schemas,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

/// List tables (with column counts) for a single schema. Called lazily when
/// the user expands a schema in the onboarding picker.
pub async fn inspect_schema_tables<C, F>(
    database: &Database,
    schema_name: &str,
    connect: C,
) -> Result<SchemaTablesResult, OxyError>
where
    C: FnOnce() -> F,
    F: Future<Output = Result<Arc<dyn DatabaseConnector>, OxyError>>,
{
    refuse_before_connect(database, "Schema inspection")?;
    let start = Instant::now();
    // Built before the connector: `schema_name` is a request parameter, and a
    // name the engine's grammar refuses must not cost a connection.
    let query = build_schema_tables_query(database, schema_name)?;
    let connector = connect().await?;

    tracing::debug!("Running schema-tables query: {}", query);
    let result = run(connector.as_ref(), &query).await?;
    let mut tables: Vec<DiscoveredTable> = table_summary_rows(&result)?
        .into_iter()
        .map(|(name, column_count)| DiscoveredTable {
            name,
            column_count: column_count.max(0) as u32,
        })
        .collect();
    tables.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(SchemaTablesResult {
        schema: schema_name.to_string(),
        tables,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

/// One query per database returning `(schema, table_count)` rows. Cheaper
/// than `build_inspect_queries` because it scans `INFORMATION_SCHEMA.TABLES`
/// (small) instead of `COLUMNS` (wide).
fn build_schema_summary_queries(database: &Database) -> Result<Vec<String>, OxyError> {
    match &database.database_type {
        DatabaseType::Snowflake(_) => {
            let datasets = database.datasets();
            let configured: Vec<&String> = datasets.keys().filter(|k| !k.is_empty()).collect();
            let where_clause = if configured.is_empty() {
                "TABLE_SCHEMA <> 'INFORMATION_SCHEMA'".to_string()
            } else {
                let in_list = configured
                    .iter()
                    .map(|s| sql_string_literal(&database.database_type, s))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("TABLE_SCHEMA IN ({in_list})")
            };
            Ok(vec![format!(
                "SELECT TABLE_SCHEMA, COUNT(*) AS TABLE_COUNT
                 FROM INFORMATION_SCHEMA.TABLES
                 WHERE {where_clause}
                 GROUP BY TABLE_SCHEMA"
            )])
        }
        DatabaseType::Bigquery(_) => database
            .datasets()
            .keys()
            .map(|dataset| {
                let scope = bigquery_configured_scope(dataset)
                    .map_err(|e| OxyError::from_kind(e.kind(), e.to_string()))?;
                Ok(format!(
                    "SELECT table_schema, COUNT(*) AS table_count
                     FROM `{scope}.INFORMATION_SCHEMA.TABLES`
                     GROUP BY table_schema"
                ))
            })
            .collect(),
        DatabaseType::ClickHouse(_) => {
            let datasets = database.datasets();
            let configured: Vec<&String> = datasets.keys().filter(|k| !k.is_empty()).collect();
            let where_clause = if configured.is_empty() {
                "database NOT IN ('system', 'INFORMATION_SCHEMA', 'information_schema')".to_string()
            } else {
                let in_list = configured
                    .iter()
                    .map(|s| sql_string_literal(&database.database_type, s))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("database IN ({in_list})")
            };
            Ok(vec![format!(
                "SELECT database AS table_schema, count() AS table_count
                 FROM system.tables
                 WHERE {where_clause}
                 GROUP BY database"
            )])
        }
        DatabaseType::DuckDB(_) | DatabaseType::MotherDuck(_) => {
            let datasets = database.datasets();
            let configured: Vec<&String> = datasets.keys().filter(|k| !k.is_empty()).collect();
            let where_clause = if configured.is_empty() {
                "schema_name NOT IN ('information_schema', 'pg_catalog', 'ducklake')".to_string()
            } else {
                let in_list = configured
                    .iter()
                    .map(|s| sql_string_literal(&database.database_type, s))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("schema_name IN ({in_list})")
            };
            Ok(vec![format!(
                "SELECT schema_name AS table_schema, COUNT(*) AS table_count
                 FROM duckdb_tables
                 WHERE {where_clause}
                 GROUP BY schema_name"
            )])
        }
        DatabaseType::Postgres(_)
        | DatabaseType::PostgresManaged(_)
        | DatabaseType::Redshift(_) => Ok(vec![
            "SELECT table_schema, COUNT(*) AS table_count
             FROM information_schema.tables
             WHERE table_schema NOT IN ('pg_catalog', 'information_schema')
             GROUP BY table_schema"
                .to_string(),
        ]),
        DatabaseType::Mysql(_) => Ok(vec![
            "SELECT table_schema, COUNT(*) AS table_count
             FROM information_schema.tables
             WHERE table_schema NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys')
             GROUP BY table_schema"
                .to_string(),
        ]),
        _ => Err(OxyError::ConfigurationError(format!(
            "Schema discovery not yet supported for database type: {:?}",
            database.database_type
        ))),
    }
}

/// One query returning `(table_name, column_count)` rows for a single schema.
///
/// `schema` is a request parameter. Every engine but BigQuery compares it as a
/// string literal, escaped by that engine's rule. BigQuery's
/// `INFORMATION_SCHEMA` is addressed through the dataset, so there the name is
/// part of an identifier: it is a dataset ID or the request is refused.
fn build_schema_tables_query(database: &Database, schema: &str) -> Result<String, OxyError> {
    let lit = sql_string_literal(&database.database_type, schema);
    match &database.database_type {
        DatabaseType::Snowflake(_) => Ok(format!(
            "SELECT TABLE_NAME, COUNT(*) AS COLUMN_COUNT
             FROM INFORMATION_SCHEMA.COLUMNS
             WHERE TABLE_SCHEMA = {lit}
             GROUP BY TABLE_NAME"
        )),
        DatabaseType::Bigquery(_) => {
            let dataset = bigquery_dataset(schema)
                .map_err(|e| OxyError::from_kind(e.kind(), e.to_string()))?;
            Ok(format!(
                "SELECT table_name, COUNT(*) AS column_count
             FROM `{dataset}.INFORMATION_SCHEMA.COLUMNS`
             GROUP BY table_name"
            ))
        }
        DatabaseType::ClickHouse(_) => Ok(format!(
            "SELECT table AS table_name, count() AS column_count
             FROM system.columns
             WHERE database = {lit}
             GROUP BY table"
        )),
        DatabaseType::DuckDB(_) | DatabaseType::MotherDuck(_) => Ok(format!(
            "SELECT table_name, COUNT(*) AS column_count
             FROM duckdb_columns
             WHERE schema_name = {lit}
             GROUP BY table_name"
        )),
        DatabaseType::Postgres(_)
        | DatabaseType::PostgresManaged(_)
        | DatabaseType::Redshift(_)
        | DatabaseType::Mysql(_) => Ok(format!(
            "SELECT table_name, COUNT(*) AS column_count
                 FROM information_schema.columns
                 WHERE table_schema = {lit}
                 GROUP BY table_name"
        )),
        _ => Err(OxyError::ConfigurationError(format!(
            "Schema discovery not yet supported for database type: {:?}",
            database.database_type
        ))),
    }
}

/// One GROUP BY query per database — collapses what the loader does in N
/// per-schema queries down to a single round-trip.
fn build_inspect_queries(database: &Database) -> Result<Vec<String>, OxyError> {
    match &database.database_type {
        DatabaseType::Snowflake(_) => {
            // INFORMATION_SCHEMA in Snowflake is per-database, so a single
            // ungrouped scan covers every schema/table the user can see.
            let datasets = database.datasets();
            let configured: Vec<&String> = datasets.keys().filter(|k| !k.is_empty()).collect();
            let where_clause = if configured.is_empty() {
                "TABLE_SCHEMA <> 'INFORMATION_SCHEMA'".to_string()
            } else {
                let in_list = configured
                    .iter()
                    .map(|s| sql_string_literal(&database.database_type, s))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("TABLE_SCHEMA IN ({in_list})")
            };
            Ok(vec![format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, COUNT(*) AS COLUMN_COUNT
                 FROM INFORMATION_SCHEMA.COLUMNS
                 WHERE {where_clause}
                 GROUP BY TABLE_SCHEMA, TABLE_NAME"
            )])
        }
        DatabaseType::Bigquery(_) => {
            // BigQuery's INFORMATION_SCHEMA is dataset-scoped, so we need one
            // query per configured dataset. `datasets()` always returns at
            // least `region-us` as a fallback for BigQuery, so this branch
            // never yields an empty vec.
            database
                .datasets()
                .keys()
                .map(|dataset| {
                    let scope = bigquery_configured_scope(dataset)
                        .map_err(|e| OxyError::from_kind(e.kind(), e.to_string()))?;
                    Ok(format!(
                        "SELECT table_schema, table_name, COUNT(*) AS column_count
                         FROM `{scope}.INFORMATION_SCHEMA.COLUMNS`
                         GROUP BY table_schema, table_name"
                    ))
                })
                .collect()
        }
        DatabaseType::ClickHouse(_) => {
            let datasets = database.datasets();
            let configured: Vec<&String> = datasets.keys().filter(|k| !k.is_empty()).collect();
            let where_clause = if configured.is_empty() {
                "database NOT IN ('system', 'INFORMATION_SCHEMA', 'information_schema')".to_string()
            } else {
                let in_list = configured
                    .iter()
                    .map(|s| sql_string_literal(&database.database_type, s))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("database IN ({in_list})")
            };
            Ok(vec![format!(
                "SELECT database AS table_schema, table AS table_name, count() AS column_count
                 FROM system.columns
                 WHERE {where_clause}
                 GROUP BY database, table"
            )])
        }
        DatabaseType::DuckDB(_) | DatabaseType::MotherDuck(_) => {
            let datasets = database.datasets();
            let configured: Vec<&String> = datasets.keys().filter(|k| !k.is_empty()).collect();
            let where_clause = if configured.is_empty() {
                "schema_name NOT IN ('information_schema', 'pg_catalog', 'ducklake')".to_string()
            } else {
                let in_list = configured
                    .iter()
                    .map(|s| sql_string_literal(&database.database_type, s))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("schema_name IN ({in_list})")
            };
            Ok(vec![format!(
                "SELECT schema_name AS table_schema, table_name, COUNT(*) AS column_count
                 FROM duckdb_columns
                 WHERE {where_clause}
                 GROUP BY schema_name, table_name"
            )])
        }
        DatabaseType::Postgres(_)
        | DatabaseType::PostgresManaged(_)
        | DatabaseType::Redshift(_) => {
            // Postgres / Redshift (via connectorx). `postgres_managed` is a real
            // Postgres, so it introspects identically — and the analyst role's
            // grants do the filtering for us: information_schema only exposes
            // objects the connected role may see, so `oxy_meta` stays hidden.
            //
            // `datasets()` is empty for
            // these since the config has no schemas list — a single
            // information_schema.columns scan covers the whole connected
            // database.
            Ok(vec![
                "SELECT table_schema, table_name, COUNT(*) AS column_count
                 FROM information_schema.columns
                 WHERE table_schema NOT IN ('pg_catalog', 'information_schema')
                 GROUP BY table_schema, table_name"
                    .to_string(),
            ])
        }
        DatabaseType::Mysql(_) => {
            // MySQL calls schemas "databases" at the connection level but
            // information_schema.columns still exposes them as table_schema.
            Ok(vec![
                "SELECT table_schema, table_name, COUNT(*) AS column_count
                 FROM information_schema.columns
                 WHERE table_schema NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys')
                 GROUP BY table_schema, table_name"
                    .to_string(),
            ])
        }
        // DOMO is single-dataset and exposes metadata through its REST client,
        // not SQL — no inspect path today.
        _ => Err(OxyError::ConfigurationError(format!(
            "Schema inspection not yet supported for database type: {:?}",
            database.database_type
        ))),
    }
}

#[cfg(test)]
mod query_tests;
#[cfg(test)]
mod run_tests;
