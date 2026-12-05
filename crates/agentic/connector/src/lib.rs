//! Database connector trait, configuration, and backend implementations.
//!
//! # Backends
//!
//! | Feature      | Connector               | Crate                  |
//! |--------------|-------------------------|------------------------|
//! | `duckdb`     | [`DuckDbConnector`]     | `duckdb`               |
//! | `postgres`   | [`PostgresConnector`]   | `tokio-postgres`       |
//! | `airhouse`   | [`AirhouseConnector`]   | `tokio-postgres`       |
//! | `clickhouse` | [`ClickHouseConnector`] | `reqwest` (HTTP API)   |
//! | `snowflake`  | [`SnowflakeConnector`]  | `snowflake-api`        |
//! | `bigquery`   | [`BigQueryConnector`]   | `gcp-bigquery-client`  |

use agentic_core::hub_task::spawn_blocking_with_hub;

/// The contract (`agentic_core::connector`, since domain wave R3) at its old
/// path, plus the Arrow extension.
pub mod connector;
/// Join-key detection shared by every backend's schema introspection, bounded
/// so a tenant-wide `_id` column cannot build millions of pairs.
pub mod join_keys;
/// The local-directory DuckDB pool port (depth G5b).
pub mod local_duckdb;
/// The pool itself and its checkouts (domain S7-4b, out of `oxy::connector`).
#[cfg(feature = "duckdb")]
pub mod local_duckdb_pool;
/// The connector a workspace preview run sends everything through, and the
/// ports and values it runs on (domain S3-7: out of the workspace runtime,
/// whose pool-backed `AirhouseBackend` stays there).
#[cfg(feature = "preview-airhouse")]
pub mod preview_airhouse;
/// The one mapping from a connector's [`SqlDialect`] to the dialect the
/// read/write classifier (`oxy_sql_rules::sql_kind`) parses as. The classifier
/// itself moved to the kernel in the custom-apps split's B2 prep.
#[cfg(feature = "write-hold")]
pub mod sql_dialect;
pub mod telemetry;
/// A typed row stream collected into JSON rows (domain S3-7: out of the
/// workspace runtime's `typed_stream`).
#[cfg(feature = "json-rows")]
pub mod typed_rows;
/// The request-scoped write hold of a workspace preview and a staging agent
/// ask, and its holding connector (domain S3-7: out of the workspace runtime).
#[cfg(feature = "write-hold")]
pub mod write_hold;
/// In the kernel since domain wave R3 (`config` and `project` since R5);
/// re-exported at their old paths.
pub use agentic_core::connector::{config, project, provider, string_literal, transaction};

/// `agentic_core::connector`'s copy of `oxy_config::redact` against the original.
#[cfg(test)]
mod redact_copy_tests;

#[cfg(feature = "duckdb")]
pub mod duckdb;

/// Pre-aggregation (rollup) reads and the rollup Parquet write, over an
/// in-memory DuckDB. Out of `agentic_semantic::preagg` in domain R6.
#[cfg(feature = "duckdb")]
pub mod rollup;

/// A connector's schema read on first `prepare_schema` and kept, never an
/// empty schema in place of a failed read. Shared by every backend that reads
/// its catalog lazily.
#[cfg(any(
    feature = "airhouse",
    feature = "postgres",
    feature = "mysql",
    feature = "domo",
    feature = "snowflake",
    feature = "bigquery"
))]
mod lazy_schema;

#[cfg(feature = "postgres")]
pub mod postgres;

/// Postgres implementation of [`transaction::SqlTransaction`] — the pinned
/// connection behind `ctx.tx()`. Gated on `postgres` only.
#[cfg(feature = "postgres")]
pub mod postgres_tx;

/// Shared typed-row helpers used by the `postgres` backend's
/// `execute_query_full`. Gated on `postgres` only.
#[cfg(feature = "postgres")]
mod postgres_typed;

/// Driver-error → author-readable, shared by BOTH Postgres paths. See the
/// module docs for why `format!("{e}")` on a `tokio_postgres::Error` loses
/// everything that identifies the failure.
#[cfg(feature = "postgres")]
mod pg_error;

/// Connect that reports the server's refusal rather than the last address's
/// io error, shared by BOTH Postgres paths. See the module docs.
#[cfg(feature = "postgres")]
mod pg_connect;

/// Airhouse: pgwire transport, DuckDB dialect, the simple query protocol.
/// Was `airhouse::connector` until depth agentic-4 P2 (2026-11-30); a
/// Sentry data-plane prefix at both paths (`oxy_telemetry::sentry_filter`).
#[cfg(feature = "airhouse")]
pub mod airhouse;

#[cfg(feature = "mysql")]
pub mod mysql;

#[cfg(feature = "domo")]
pub mod domo;

#[cfg(feature = "clickhouse")]
pub mod clickhouse;

/// Typed-row helpers for the ClickHouse backend's `execute_query_full`.
/// Parses CH type strings (with `Nullable` / `LowCardinality` wrappers) and
/// JSONCompact cell values into `TypedValue`s.
#[cfg(feature = "clickhouse")]
mod clickhouse_typed;

#[cfg(feature = "snowflake")]
pub mod snowflake;

#[cfg(feature = "bigquery")]
pub mod bigquery;

/// Typed-row helpers for the BigQuery backend's `execute_query_full`:
/// `FieldType` → `TypedDataType` and `ResultSet` cell decoding.
#[cfg(feature = "bigquery")]
mod bigquery_typed;

// ── Config re-exports ─────────────────────────────────────────────────────────

pub use config::{
    BigQueryConfig, ClickHouseConfig, ConnectorConfig, DomoConfig, DuckDbConfig,
    DuckDbLoadStrategy, DuckDbRawConfig, DuckDbUrlConfig, MysqlConfig, PostgresConfig,
    SnowflakeAuth, SnowflakeConfig, SsoUrlCallback,
};

// ── Trait re-exports ──────────────────────────────────────────────────────────

pub use connector::{
    ColumnStats, ConnectorError, DatabaseConnector, ExecutionResult, FirstRowPlan,
    QueryFailedDetails, ResultCap, ResultSummary, SchemaColumnInfo, SchemaInfo, SchemaTableInfo,
    SqlDialect, SqlScript, estimate_row_bytes, first_row_of, first_row_probe_sql, guard_row_stream,
    is_returning_statement, is_wrappable_select, normalize_sql, plan_first_row, plan_sql_script,
    read_only_unsupported, split_sql_statements, strip_leading_noise, with_trailing_comment,
};

pub use local_duckdb::LocalDuckDb;
pub use project::ProjectConnectors;
pub use provider::ConnectorProvider;
pub use string_literal::StringLiteral;

pub use transaction::{SqlTransaction, TxParams};

#[cfg(feature = "arrow")]
pub use connector::{ArrowCapable, ArrowQueryStream, AsArrowConnector};

// ── Connector re-exports ──────────────────────────────────────────────────────

#[cfg(feature = "duckdb")]
pub use duckdb::{DuckDbConnection, DuckDbConnector, LoadStrategy, TableInfo, TableSource};

#[cfg(feature = "postgres")]
pub use postgres::PostgresConnector;

#[cfg(feature = "airhouse")]
pub use airhouse::AirhouseConnector;

#[cfg(feature = "mysql")]
pub use mysql::MysqlConnector;

#[cfg(feature = "domo")]
pub use domo::DomoConnector;

#[cfg(feature = "clickhouse")]
pub use clickhouse::ClickHouseConnector;

#[cfg(feature = "snowflake")]
pub use snowflake::SnowflakeConnector;

#[cfg(feature = "bigquery")]
pub use bigquery::BigQueryConnector;

// ── build_connector ───────────────────────────────────────────────────────────

/// Construct a `Box<dyn DatabaseConnector>` from a sync-compatible config.
///
/// Only [`ConnectorConfig::DuckDb`], [`ConnectorConfig::DuckDbRaw`], and
/// [`ConnectorConfig::DuckDbUrl`] are supported here (DuckDB opens
/// synchronously).  For all other variants use [`build_connector_async`].
///
/// Returns `Err(ConnectorError::ConnectionError)` if the requested backend is
/// not compiled in (missing feature flag) or if the backend itself fails to
/// initialise.
pub fn build_connector(cfg: ConnectorConfig) -> Result<Box<dyn DatabaseConnector>, ConnectorError> {
    match cfg {
        ConnectorConfig::DuckDb(c) => {
            #[cfg(feature = "duckdb")]
            {
                use crate::duckdb::{DuckDbConnector, LoadStrategy};

                let strategy = match c.load_strategy {
                    DuckDbLoadStrategy::View => LoadStrategy::View,
                    DuckDbLoadStrategy::Materialized => LoadStrategy::Materialized,
                };
                // Cached: runs build their connectors fresh, and re-reading
                // an unchanged directory cost every run its whole file scan.
                let connector = if c.reuse_cached_directory {
                    DuckDbConnector::from_directory_cached(&c.data_dir, strategy)
                } else {
                    DuckDbConnector::from_directory(&c.data_dir, strategy)
                }
                .map_err(|e| ConnectorError::ConnectionError(e.to_string()))?;
                Ok(Box::new(connector))
            }
            #[cfg(not(feature = "duckdb"))]
            {
                let _ = c;
                Err(ConnectorError::ConnectionError(
                    "DuckDB support is not compiled in — enable the 'duckdb' feature on \
                     agentic-connector"
                        .into(),
                ))
            }
        }
        ConnectorConfig::DuckDbRaw(c) => {
            #[cfg(feature = "duckdb")]
            {
                use crate::duckdb::DuckDbConnector;

                // A connector's own database: transient (`oxy_duckdb_limits`).
                let conn = oxy_duckdb_limits::open_in_memory_transient()
                    .map_err(|e| ConnectorError::ConnectionError(e.to_string()))?;
                for stmt in &c.init_statements {
                    conn.execute_batch(stmt).map_err(|e| {
                        ConnectorError::query_failed(c.redact(stmt), c.redact(&e.to_string()))
                    })?;
                }
                Ok(Box::new(DuckDbConnector::new(conn)))
            }
            #[cfg(not(feature = "duckdb"))]
            {
                let _ = c;
                Err(ConnectorError::ConnectionError(
                    "DuckDB support is not compiled in — enable the 'duckdb' feature on \
                     agentic-connector"
                        .into(),
                ))
            }
        }
        ConnectorConfig::DuckDbUrl(c) => {
            #[cfg(feature = "duckdb")]
            {
                use crate::duckdb::DuckDbConnector;
                use ::duckdb::Connection;

                // Bounded as every server-side DuckDB is (`oxy_duckdb_limits`).
                let config = oxy_duckdb_limits::config().and_then(|config| {
                    if c.read_only {
                        config.access_mode(::duckdb::AccessMode::ReadOnly)
                    } else {
                        Ok(config)
                    }
                });
                let conn = config
                    .and_then(|config| Connection::open_with_flags(&c.url, config))
                    .map_err(|e| ConnectorError::ConnectionError(c.redact(&e.to_string())))?;
                Ok(Box::new(DuckDbConnector::new(conn)))
            }
            #[cfg(not(feature = "duckdb"))]
            {
                let _ = c;
                Err(ConnectorError::ConnectionError(
                    "DuckDB support is not compiled in — enable the 'duckdb' feature on \
                     agentic-connector"
                        .into(),
                ))
            }
        }
        other => Err(ConnectorError::ConnectionError(format!(
            "use build_connector_async for {:?}",
            std::mem::discriminant(&other)
        ))),
    }
}

/// The lazily-connecting connector both Postgres-wire configs build.
#[cfg(feature = "postgres")]
fn postgres_connector(c: &PostgresConfig) -> PostgresConnector {
    PostgresConnector::with_sslmode(
        &c.host,
        c.port,
        &c.user,
        &c.password,
        &c.database,
        c.sslmode.as_deref(),
    )
}

/// Construct a `Box<dyn DatabaseConnector>` from any config, including those
/// that require async connection setup (Postgres, ClickHouse, Snowflake, BigQuery).
pub async fn build_connector_async(
    cfg: ConnectorConfig,
) -> Result<Box<dyn DatabaseConnector>, ConnectorError> {
    match cfg {
        ConnectorConfig::DuckDb(_)
        | ConnectorConfig::DuckDbRaw(_)
        | ConnectorConfig::DuckDbUrl(_) => {
            // DuckDB variants open synchronously — delegate to spawn_blocking
            // so we don't block the async runtime.
            let result: Result<Box<dyn DatabaseConnector>, ConnectorError> =
                spawn_blocking_with_hub(move || build_connector(cfg))
                    .await
                    .map_err(|e| {
                        ConnectorError::ConnectionError(format!("task join error: {e}"))
                    })?;
            result
        }

        #[cfg(feature = "postgres")]
        ConnectorConfig::Postgres(c) => Ok(Box::new(postgres_connector(&c))),
        // The same wire and the same dialect, but Redshift reads a backslash
        // inside a string literal where Postgres does not.
        #[cfg(feature = "postgres")]
        ConnectorConfig::Redshift(c) => Ok(Box::new(postgres_connector(&c).redshift())),

        #[cfg(feature = "mysql")]
        ConnectorConfig::Mysql(c) => {
            let conn =
                MysqlConnector::new(&c.host, c.port, &c.user, &c.password, &c.database).await?;
            Ok(Box::new(conn))
        }

        #[cfg(feature = "domo")]
        ConnectorConfig::Domo(c) => {
            let conn = DomoConnector::new(c.base_url, c.developer_token, c.dataset_id).await?;
            Ok(Box::new(conn))
        }

        #[cfg(feature = "clickhouse")]
        ConnectorConfig::ClickHouse(c) => {
            let conn = ClickHouseConnector::new(c.url, c.user, c.password, c.database).await?;
            Ok(Box::new(conn))
        }

        #[cfg(feature = "snowflake")]
        ConnectorConfig::Snowflake(c) => {
            let conn = SnowflakeConnector::new(
                c.account,
                c.username,
                c.auth,
                c.role,
                c.warehouse,
                c.database,
                c.schema,
            )
            .await?;
            Ok(Box::new(conn))
        }

        #[cfg(feature = "bigquery")]
        ConnectorConfig::BigQuery(c) => {
            let conn = match c.key_json {
                Some(key_json) => {
                    BigQueryConnector::from_key_json(&key_json, c.project_id, c.datasets).await?
                }
                None => BigQueryConnector::new(&c.key_path, c.project_id, c.datasets).await?,
            };
            Ok(Box::new(conn))
        }

        #[allow(unreachable_patterns)]
        other => Err(ConnectorError::ConnectionError(format!(
            "backend not compiled in for {:?}",
            std::mem::discriminant(&other)
        ))),
    }
}

/// Build multiple named connectors from resolved configs.
///
/// Individual connector failures are logged and skipped — only successfully
/// opened connectors appear in the returned map.  An empty map is perfectly
/// valid (the solver will catch it as `ConfigError::NoDatabases`).
///
/// The connectors open at once, each against its own database, so a run
/// waits for the slowest rather than for their sum. Their answers are taken
/// in `configs` order, so the failures log in that order and a name given
/// twice keeps the later one, as when they opened one at a time.
pub async fn build_named_connectors(
    configs: Vec<(String, ConnectorConfig)>,
) -> std::collections::HashMap<String, std::sync::Arc<dyn DatabaseConnector>> {
    let opening = configs
        .into_iter()
        .map(|(name, config)| async move { (name, build_connector_async(config).await) });
    let mut result = std::collections::HashMap::new();
    for (name, built) in futures::future::join_all(opening).await {
        match built {
            Ok(connector) => {
                result.insert(name, std::sync::Arc::from(connector));
            }
            Err(e) => {
                tracing::warn!(connector = %name, "skipping connector: {e}");
            }
        }
    }
    result
}
