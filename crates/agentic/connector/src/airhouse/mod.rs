//! Airhouse connector implementation.
//!
//! Airhouse speaks the PostgreSQL wire protocol but executes SQL in the DuckDB
//! dialect under the hood. This connector connects via `tokio_postgres` but:
//!
//! 1. Reports `SqlDialect::DuckDb` so solvers generate DuckDB-flavoured SQL.
//! 2. Uses the **simple query protocol** (`simple_query`) for every server call
//!    instead of the extended/prepared-statement protocol that `PostgresConnector`
//!    uses. Airhouse's extended-protocol column metadata is not fully compatible
//!    with `tokio_postgres` (row-index access fails with "invalid column `0`"),
//!    so we stick to `simple_query` which returns every value as a text string
//!    keyed by column name — a much smaller protocol surface.
//! 3. Uses DuckDB-native introspection (`information_schema.columns` with
//!    DuckDB semantics, `::VARCHAR` casts, `DOUBLE` type, `STDDEV_POP`).
//!
//! # WARNING: No TLS
//!
//! This connector uses [`tokio_postgres::NoTls`] — all traffic (credentials
//! **and** query data) is sent in plaintext. This is intentional for the
//! current deployment model where Airhouse runs on a private network segment
//! that is unreachable from the public internet. **Do not expose this connector
//! over an untrusted network without adding TLS.** A `tls: bool` field in the
//! config is the tracked follow-up for operators who need transport encryption.

mod drop_batch;
mod fetch;
mod schema;
mod session_state;
mod statement_kind;
mod typed;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use futures::StreamExt;
use tokio_postgres::{Client, NoTls, SimpleQueryMessage};

use crate::{
    ColumnStats, ConnectorError, DatabaseConnector, ExecutionResult, QueryFailedDetails,
    ResultSummary, SchemaInfo, SqlDialect, normalize_sql,
};
use agentic_core::result::{
    BoxedRowStream, CellValue, ColumnSpec, QueryResult, QueryRow, TypedRowError, TypedRowStream,
    TypedValue,
};

use self::statement_kind::{StatementKind, classify};
use self::typed::{describe_type_to_typed, parse_cell};

// ── Error helpers ─────────────────────────────────────────────────────────────

/// Build a structured [`QueryFailedDetails`] from a `tokio_postgres` error.
///
/// Airhouse speaks pgwire, so `as_db_error()` carries DuckDB's error message
/// alongside the SQLSTATE-equivalent code (and, when available, `DETAIL` /
/// `HINT` / `POSITION`). Surfacing those as separate fields lets the IDE
/// render the error as a structured block. Mirrors the postgres connector's
/// `pg_query_failed`; intentionally duplicated to avoid making the helper
/// public on `agentic-connector` (which would force its `postgres` feature
/// onto every consumer).
fn airhouse_query_failed(sql: &str, e: &tokio_postgres::Error) -> QueryFailedDetails {
    let sql = sql.to_string();
    if let Some(db) = e.as_db_error() {
        QueryFailedDetails {
            sql,
            message: db.message().to_string(),
            code: Some(db.code().code().to_string()),
            detail: db.detail().map(|s| s.to_string()),
            hint: db.hint().map(|s| s.to_string()),
            position: db.position().and_then(|p| match p {
                tokio_postgres::error::ErrorPosition::Original(n) => Some(*n),
                tokio_postgres::error::ErrorPosition::Internal { .. } => None,
            }),
        }
    } else {
        QueryFailedDetails {
            sql,
            message: e.to_string(),
            ..Default::default()
        }
    }
}

// ── Value helpers ─────────────────────────────────────────────────────────────

/// Parse a text cell from Airhouse (all simple-query values come back as text)
/// into a [`CellValue`].
fn text_to_cell(opt: Option<&str>) -> CellValue {
    match opt {
        None => CellValue::Null,
        Some(s) => {
            if let Ok(n) = s.parse::<i64>() {
                CellValue::Number(n as f64)
            } else if let Ok(n) = s.parse::<f64>() {
                CellValue::Number(n)
            } else {
                CellValue::Text(s.to_string())
            }
        }
    }
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Format a `tokio_postgres::Error` so the SQLSTATE + server message
/// (when present) survive the trip into `ConnectorError::ConnectionError`.
///
/// `Display` on `tokio_postgres::Error` collapses to terse strings like
/// `"connection error"` / `"db error"` which throws away the server's
/// `ErrorResponse` payload — exactly the bit operators need to debug
/// SCRAM mismatches, missing tenants, or transport failures. This walks
/// the source chain instead.
fn format_pg_error(e: &tokio_postgres::Error) -> String {
    use std::error::Error;

    if let Some(db_err) = e.as_db_error() {
        // Server-sent ErrorResponse: SQLSTATE + message is the actionable
        // bit. Include the high-level kind so operators can tell whether
        // the error was raised during connect, a query, etc.
        return format!(
            "{} [SQLSTATE {}] {}",
            e,
            db_err.code().code(),
            db_err.message()
        );
    }
    // No DbError → typically a transport / IO failure. Concatenate the
    // source chain so the underlying io::Error message shows up.
    let mut out = e.to_string();
    let mut src: Option<&dyn Error> = e.source();
    while let Some(next) = src {
        out.push_str(": ");
        out.push_str(&next.to_string());
        src = next.source();
    }
    out
}

// ── Connector ─────────────────────────────────────────────────────────────────

/// Airhouse-backed connector: pgwire transport, DuckDB dialect.
pub struct AirhouseConnector {
    client: Arc<tokio::sync::Mutex<Client>>,
    /// Read on the first [`prepare_schema`](DatabaseConnector::prepare_schema),
    /// not by [`new`](Self::new): a plain query never needs it ([`schema`]).
    schema: crate::lazy_schema::LazySchema,
    /// `false` once the pgwire connection driver task has ended (the
    /// connection was closed or errored — e.g. the Airhouse DP restarted).
    /// Lets a connector pool detect a dead connection on checkout without a
    /// round-trip or contending on the query mutex.
    alive: Arc<AtomicBool>,
    /// Set by [`AirhouseConnector::shared_session`]: this connection serves
    /// more than one requester, so statements that change session state are
    /// refused ([`session_state`]).
    shared_session: bool,
    /// When the ephemeral credential this connection authenticated with stops
    /// being accepted, as unix seconds — set by
    /// [`AirhouseConnector::credential_expires_at`]. `None` for a credential
    /// that does not expire (static airhouse).
    ///
    /// **Airhouse closes the socket when a session's credential expires**, by
    /// design: SQLSTATE alone does not evict libpq-family drivers. Without this
    /// the only signal is [`Self::is_live`] going false *after* the close, so a
    /// pool rebuilds on a request's critical path — through airhouse's
    /// admission queue. Knowing the deadline lets a pool retire the connection
    /// before airhouse kills it. See `airhouse_pool::expiry`.
    credential_expires_at: Option<u64>,
    /// A slot in the connecting process's airhouse connection budget, held for
    /// as long as this connection is open and released when it drops — see
    /// `airhouse_pool::ceiling`. Carried here rather than by the pool so the
    /// count follows the socket's life exactly, including a connection that
    /// outlives its pool slot because a request still holds it.
    ///
    /// The connector itself never reads this; owning it is the whole job.
    _budget_permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

/// The bound on one whole connect (TCP, startup and auth): the same 30 s the
/// tenant client in the `airhouse` crate holds (`DEFAULT_CONNECT_TIMEOUT_SECS`
/// there). That crate is a sibling infrastructure crate this one may not depend
/// on, so the value is repeated: change both together. It is a constant here,
/// not the tenant client's env knob, because an `OXY_*` read belongs in
/// `oxy_surface_core::config`, which this crate sits below.
/// `tokio_postgres::Config::connect_timeout` is not enough: it bounds only the
/// TCP connect, which a proxy completes at once, so a startup it then holds
/// half open stalled for an hour in production (2026-09-17).
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

type PgConnection =
    tokio_postgres::Connection<tokio_postgres::Socket, tokio_postgres::tls::NoTlsStream>;

/// One connect attempt, bounded end to end by `limit`. A timeout is a
/// [`ConnectorError::ConnectionError`], the same class as a refused connect, and
/// says so: nothing was lost and the next attempt may succeed.
async fn connect_bounded(
    config: &tokio_postgres::Config,
    limit: std::time::Duration,
) -> Result<(tokio_postgres::Client, PgConnection), ConnectorError> {
    match tokio::time::timeout(limit, config.connect(NoTls)).await {
        Ok(connected) => {
            connected.map_err(|e| ConnectorError::ConnectionError(format_pg_error(&e)))
        }
        Err(_) => Err(ConnectorError::ConnectionError(format!(
            "airhouse connect timed out after {}s (TCP, startup and auth); the server accepted \
             or held the connection but did not answer. Retry; if it repeats, Airhouse or the \
             proxy in front of it is unhealthy",
            limit.as_secs()
        ))),
    }
}

impl AirhouseConnector {
    /// Connect to an Airhouse instance. The schema is not read here but on
    /// the first [`prepare_schema`](DatabaseConnector::prepare_schema), so a
    /// connection that only runs queries never pays for the catalog.
    ///
    /// The whole connect (TCP, startup and auth) is bounded by
    /// `CONNECT_TIMEOUT` (30 s).
    pub async fn new(
        host: &str,
        port: u16,
        user: &str,
        password: &str,
        database: &str,
    ) -> Result<Self, ConnectorError> {
        let mut config = tokio_postgres::Config::new();
        config.host(host);
        config.port(port);
        config.user(user);
        config.password(password);
        config.dbname(database);
        Self::connect_with(&config, CONNECT_TIMEOUT).await
    }

    /// Connect with `config`, giving up after `limit`.
    async fn connect_with(
        config: &tokio_postgres::Config,
        limit: std::time::Duration,
    ) -> Result<Self, ConnectorError> {
        let (client, connection) = connect_bounded(config, limit).await?;

        let alive = Arc::new(AtomicBool::new(true));
        let alive_for_driver = Arc::clone(&alive);
        tokio::spawn(async move {
            // WARN, not ERROR: a driver ending is the *notification* of a
            // dropped connection, and the very next line handles it — every
            // `AirhouseConnector` is built inside `airhouse_pool::get_or_build`,
            // which checks `is_live()` on checkout and rebuilds a dead slot in
            // place. A DP restart is expected to produce this line and nothing
            // is broken when it does; queries lost in the window report
            // themselves at their own call sites. ERROR filed it as a Sentry
            // issue (`crates/server/src/logging.rs`: error → event, warn →
            // breadcrumb) implying someone must act on a self-healing event —
            // 31 of them in the week to 2026-09-28. The cameras driver already
            // logs the identical situation at WARN ("cameras airhouse
            // connection dropped"). Breadcrumb still carries the transport
            // cause, which is what explains a burst of query failures.
            if let Err(e) = connection.await {
                tracing::warn!("airhouse connection driver error: {e}");
            }
            // The driver future resolves only when the connection is gone
            // (clean close or error). Mark the connector dead so the pool
            // rebuilds instead of handing out a defunct connection.
            alive_for_driver.store(false, Ordering::Release);
        });

        Ok(Self {
            client: Arc::new(tokio::sync::Mutex::new(client)),
            schema: crate::lazy_schema::LazySchema::default(),
            alive,
            shared_session: false,
            credential_expires_at: None,
            _budget_permit: None,
        })
    }

    /// Hold `permit` — a slot in the caller's process-wide airhouse connection
    /// budget — until this connection is dropped.
    pub fn holding_budget_permit(mut self, permit: tokio::sync::OwnedSemaphorePermit) -> Self {
        self._budget_permit = Some(permit);
        self
    }

    /// Record when the credential this connection authenticated with expires,
    /// so a pool can retire the connection before airhouse closes it.
    ///
    /// Takes unix seconds; a value in the past is kept as given (the caller's
    /// clock is the one that matters, and a pool treats it as already spent).
    pub fn credential_expires_at(mut self, unix_secs: u64) -> Self {
        self.credential_expires_at = Some(unix_secs);
        self
    }

    /// When this connection's credential expires, as unix seconds, if known.
    pub fn credential_deadline(&self) -> Option<u64> {
        self.credential_expires_at
    }

    /// Mark this connection as shared between requesters (a pooled
    /// connection): from now on it refuses any statement whose effect outlives
    /// it on the server-side session (`SET`, a temp object, `USE`, `ATTACH`,
    /// `PRAGMA`, transaction control), since the next requester would inherit
    /// it. See [`session_state`].
    pub fn shared_session(mut self) -> Self {
        self.shared_session = true;
        self
    }

    fn refuse_session_state(&self, sql: &str) -> Result<(), ConnectorError> {
        if self.shared_session {
            session_state::refuse_on_shared_session(sql)
        } else {
            Ok(())
        }
    }

    /// True while the underlying pgwire connection is still open. Cheap,
    /// non-blocking, no round-trip — safe to call on every pool checkout.
    pub fn is_live(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
}

// ── DatabaseConnector impl ────────────────────────────────────────────────────

#[async_trait]
impl DatabaseConnector for AirhouseConnector {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::DuckDb
    }

    /// The managed kind is opened read-only through another connector, so a
    /// person who meets this one has a hand-configured Airhouse.
    fn product_name(&self) -> &'static str {
        "static Airhouse"
    }

    /// The one transaction a shared session runs: it begins and ends inside
    /// one message, so nothing of it reaches the next requester ([`drop_batch`]).
    #[tracing::instrument(
        target = "agentic_connector::query",
        name = "db.query",
        skip_all,
        err(level = "info", Display),
        fields(
            otel.name = "DROP TABLE batch airhouse",
            otel.kind = "client",
            db.system.name = "airhouse",
            db.operation.name = "DROP TABLE",
            oxy.db.method = "drop_tables_in_one_transaction",
            oxy.db.tables = tables.len(),
        )
    )]
    async fn drop_tables_in_one_transaction(
        &self,
        schema: &str,
        tables: &[String],
    ) -> Result<(), ConnectorError> {
        let Some(sql) = drop_batch::sql(schema, tables) else {
            return Ok(());
        };
        drop_batch::run(Arc::clone(&self.client), Arc::clone(&self.alive), sql).await
    }

    #[tracing::instrument(
        target = "agentic_connector::query",
        name = "db.query",
        skip_all,
        err(level = "info", Display),
        fields(
            otel.name = %crate::telemetry::span_name(sql, "airhouse"),
            otel.kind = "client",
            db.system.name = "airhouse",
            db.operation.name = %crate::telemetry::operation_name(sql),
            db.query.text = %crate::telemetry::query_text(sql),
            oxy.db.method = "execute_query",
            oxy.db.sample_limit = sample_limit,
        )
    )]
    async fn execute_query(
        &self,
        sql: &str,
        sample_limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        let sql = normalize_sql(sql);
        self.refuse_session_state(sql)?;

        match classify(sql) {
            // DDL/DML: execute directly, return empty results.
            StatementKind::DdlDml => {
                return self
                    .client
                    .lock()
                    .await
                    .simple_query(sql)
                    .await
                    .map(|_| ExecutionResult {
                        result: QueryResult {
                            columns: vec![],
                            rows: vec![],
                            total_row_count: 0,
                            truncated: false,
                        },
                        summary: ResultSummary {
                            row_count: 0,
                            columns: vec![],
                        },
                    })
                    .map_err(|e| ConnectorError::QueryFailed(airhouse_query_failed(sql, &e)));
            }
            // Statement-form (SHOW, EXPLAIN, …): execute directly, capture
            // all rows verbatim with text columns. Cannot be wrapped in
            // `CREATE TEMP TABLE … AS (…)` or `SELECT … FROM (…)`.
            StatementKind::Statement => {
                let messages = self
                    .client
                    .lock()
                    .await
                    .simple_query(sql)
                    .await
                    .map_err(|e| ConnectorError::QueryFailed(airhouse_query_failed(sql, &e)))?;
                return Ok(execution_result_from_messages(&messages, sample_limit));
            }
            StatementKind::Subquery => {}
        }

        // Subquery DQL: introspect + count + sample + profile WITHOUT
        // materialising the user's result into a `CREATE TEMP TABLE`.
        //
        // Airhouse backs every connection with a server-side DuckDB session,
        // and `CREATE TEMP TABLE _agentic_tmp AS (...)` materialised the FULL
        // result set into that session's memory for the duration of the call —
        // a large result could spike (and, until the DROP, pin) the tenant's
        // DuckDB session memory. Instead we wrap the query as a subquery
        // `(sql) AS _q` (the same shape `execute_query_full` already uses) so
        // nothing is held server-side between statements.
        //
        // Cost: the user query is planned once (DESCRIBE) and executed twice
        // (count+stats in one pass, sample in another) instead of materialised
        // once and re-scanned. For a non-deterministic query the sample may not
        // perfectly match the stats — acceptable for a sample (unlike
        // `execute_query_full`, which executes once).
        let client = self.client.lock().await;

        // 1. Column names + types via DuckDB's DESCRIBE of the raw query.
        //    A failed DESCRIBE here is the user's query failing — surface their
        //    SQL (not the DESCRIBE wrapper) in the structured error.
        let describe_sql = format!("DESCRIBE {sql}");
        let describe_messages = client
            .simple_query(&describe_sql)
            .await
            .map_err(|e| ConnectorError::QueryFailed(airhouse_query_failed(sql, &e)))?;

        let mut column_names: Vec<String> = Vec::new();
        let mut column_types: Vec<String> = Vec::new();
        for msg in &describe_messages {
            if let SimpleQueryMessage::Row(row) = msg {
                let name = row
                    .get("column_name")
                    .ok_or_else(|| {
                        ConnectorError::query_failed(
                            describe_sql.clone(),
                            "DESCRIBE row missing column_name".to_string(),
                        )
                    })?
                    .to_string();
                let ty = row.get("column_type").unwrap_or_default().to_string();
                column_names.push(name);
                column_types.push(ty);
            }
        }
        let col_count = column_names.len();

        // 2. Total row count + per-column stats in a SINGLE pass over the
        //    subquery. Each column contributes 6 aliased expressions; TRY_CAST
        //    to DOUBLE returns NULL for non-numeric columns so mean/std_dev come
        //    back NULL naturally. The dedicated `_agentic_n` alias holds the row
        //    count so it can't collide with a user column named `n`.
        const COUNT_ALIAS: &str = "_agentic_n";
        let stats_select = if col_count == 0 {
            format!("SELECT COUNT(*) AS {COUNT_ALIAS}")
        } else {
            let exprs: String = column_names
                .iter()
                .enumerate()
                .map(|(i, col)| {
                    let q = quote_ident(col);
                    format!(
                        "(COUNT(*) - COUNT({q}))::VARCHAR AS c{i}_nc, \
                         COUNT(DISTINCT {q})::VARCHAR AS c{i}_dc, \
                         MIN({q})::VARCHAR AS c{i}_mn, \
                         MAX({q})::VARCHAR AS c{i}_mx, \
                         AVG(TRY_CAST({q} AS DOUBLE))::VARCHAR AS c{i}_avg, \
                         STDDEV_POP(TRY_CAST({q} AS DOUBLE))::VARCHAR AS c{i}_sd"
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("SELECT COUNT(*) AS {COUNT_ALIAS}, {exprs}")
        };
        let stats_sql = format!("{stats_select} FROM ({sql}) AS _q");
        let stats_messages = client
            .simple_query(&stats_sql)
            .await
            .map_err(|e| ConnectorError::QueryFailed(airhouse_query_failed(sql, &e)))?;
        let stats_row = stats_messages.iter().find_map(|m| match m {
            SimpleQueryMessage::Row(r) => Some(r),
            _ => None,
        });
        let total_row_count = stats_row
            .and_then(|r| r.get(COUNT_ALIAS).and_then(|s| s.parse::<u64>().ok()))
            .unwrap_or(0);

        let col_stats: Vec<ColumnStats> = column_names
            .iter()
            .enumerate()
            .map(|(i, col)| column_stats(i, col, column_types.get(i).cloned(), stats_row))
            .collect();

        // 3. Sample rows — cast every column to VARCHAR for uniform decoding.
        let sample_rows: Vec<QueryRow> = if col_count == 0 {
            Vec::new()
        } else {
            let cast_cols: String = column_names
                .iter()
                .map(|c| {
                    let q = quote_ident(c);
                    format!("{q}::VARCHAR AS {q}")
                })
                .collect::<Vec<_>>()
                .join(", ");
            let sample_sql = format!("SELECT {cast_cols} FROM ({sql}) AS _q LIMIT {sample_limit}");

            let messages = client
                .simple_query(&sample_sql)
                .await
                .map_err(|e| ConnectorError::query_failed(sample_sql.clone(), e.to_string()))?;

            let mut rows = Vec::new();
            for msg in &messages {
                if let SimpleQueryMessage::Row(r) = msg {
                    let cells = column_names
                        .iter()
                        .map(|c| text_to_cell(r.get(c.as_str())))
                        .collect();
                    rows.push(QueryRow(cells));
                }
            }
            rows
        };

        let truncated = (sample_rows.len() as u64) < total_row_count;
        Ok(ExecutionResult {
            result: QueryResult {
                columns: column_names,
                rows: sample_rows,
                total_row_count,
                truncated,
            },
            summary: ResultSummary {
                row_count: total_row_count,
                columns: col_stats,
            },
        })
    }

    #[tracing::instrument(
        target = "agentic_connector::query",
        name = "db.query",
        skip_all,
        err(level = "info", Display),
        fields(
            otel.name = %crate::telemetry::span_name(sql, "airhouse"),
            otel.kind = "client",
            db.system.name = "airhouse",
            db.operation.name = %crate::telemetry::operation_name(sql),
            db.query.text = %crate::telemetry::query_text(sql),
            oxy.db.method = "execute_query_full",
        )
    )]
    async fn execute_query_full(&self, sql: &str) -> Result<TypedRowStream, ConnectorError> {
        let sql = normalize_sql(sql);
        self.refuse_session_state(sql)?;

        match classify(sql) {
            // DDL/DML: execute directly, no row stream.
            StatementKind::DdlDml => {
                return self
                    .client
                    .lock()
                    .await
                    .simple_query(sql)
                    .await
                    .map(|_| TypedRowStream::from_rows(vec![], vec![]))
                    .map_err(|e| ConnectorError::QueryFailed(airhouse_query_failed(sql, &e)));
            }
            // Statement-form (SHOW, EXPLAIN, …): execute directly, capture
            // all rows in one shot with text columns. Cannot be wrapped in
            // `DESCRIBE (…)` or `SELECT … FROM (…)` for introspection.
            StatementKind::Statement => {
                let messages = self
                    .client
                    .lock()
                    .await
                    .simple_query(sql)
                    .await
                    .map_err(|e| ConnectorError::QueryFailed(airhouse_query_failed(sql, &e)))?;
                return Ok(typed_row_stream_from_messages(&messages));
            }
            StatementKind::Subquery => {}
        }

        // Subquery DQL: introspect column types via DESCRIBE (no temp table),
        // then stream every row from one execution of a subquery wrapper
        // (`fetch`). A failed DESCRIBE here is the user's query failing —
        // surface their SQL (not the `DESCRIBE` wrapper) so the structured
        // error block points at the statement they actually typed.
        let describe_sql = format!("DESCRIBE {sql}");
        let columns = {
            let client = self.client.lock().await;
            let messages = client
                .simple_query(&describe_sql)
                .await
                .map_err(|e| ConnectorError::QueryFailed(airhouse_query_failed(sql, &e)))?;
            let mut cols: Vec<ColumnSpec> = Vec::new();
            for msg in &messages {
                if let SimpleQueryMessage::Row(row) = msg {
                    let name = row
                        .get("column_name")
                        .ok_or_else(|| {
                            ConnectorError::query_failed(
                                describe_sql.clone(),
                                "DESCRIBE row missing column_name".to_string(),
                            )
                        })?
                        .to_string();
                    let ty_str = row.get("column_type").unwrap_or_default();
                    cols.push(ColumnSpec {
                        name,
                        data_type: describe_type_to_typed(ty_str),
                    });
                }
            }
            cols
        };

        if columns.is_empty() {
            return Ok(TypedRowStream::from_rows(vec![], vec![]));
        }

        let cast_cols: String = columns
            .iter()
            .map(|c| {
                let q = quote_ident(&c.name);
                format!("{q}::VARCHAR AS {q}")
            })
            .collect::<Vec<_>>()
            .join(", ");

        // One execution, streamed: paging an unordered query by OFFSET re-ran it
        // per page, and DuckDB's parallel order differs per run (see `fetch`).
        // The stream owns the client lock until it is drained or dropped.
        let client = Arc::clone(&self.client).lock_owned().await;
        let row_columns = columns.clone();
        let rows = fetch::read_rows(
            move |select| async move {
                let messages = client.simple_query_raw(&select).await?;
                Ok::<_, tokio_postgres::Error>(messages.map(move |msg| {
                    let _client = &client;
                    msg.map(|msg| match msg {
                        SimpleQueryMessage::Row(row) => {
                            Some(parse_airhouse_row(&row, &row_columns))
                        }
                        _ => None,
                    })
                }))
            },
            &cast_cols,
            sql,
        )
        .await
        .map_err(|e| ConnectorError::QueryFailed(airhouse_query_failed(sql, &e)))?;
        let stream: BoxedRowStream = Box::pin(rows.map(|row| {
            // Not `e.to_string()`: that is the bare "db error" and drops the
            // server's message — see `format_pg_error`.
            row.map_err(|e| TypedRowError::DriverError(format_pg_error(&e)))
                .and_then(|row| row)
        }));

        Ok(TypedRowStream {
            columns,
            rows: stream,
            // TODO(large-query-guards): wire the agentic-connector `ResultCap`
            // backstop here too (airhouse is pgwire/DuckDB-dialect). Tracked as a
            // follow-up alongside Domo. None = does not signal truncation.
            truncated: None,
        })
    }

    #[tracing::instrument(
        target = "agentic_connector::query",
        name = "db.query",
        skip_all,
        err(level = "info", Display),
        fields(
            otel.name = %crate::telemetry::span_name(sql, "airhouse"),
            otel.kind = "client",
            db.system.name = "airhouse",
            db.operation.name = %crate::telemetry::operation_name(sql),
            db.query.text = %crate::telemetry::query_text(sql),
            oxy.db.method = "execute_query_full_untyped",
        )
    )]
    async fn execute_query_full_untyped(
        &self,
        sql: &str,
    ) -> Result<TypedRowStream, ConnectorError> {
        // World-model dashboard fast path. Its tiles already `::VARCHAR`-cast every
        // column and render text, so the typed `execute_query_full` path's
        // per-query `DESCRIBE` round-trip (column types, used only to re-cast to
        // VARCHAR and parse back) is pure overhead here — and it DOUBLES the
        // statements serialized over this connector's single client mutex, which
        // is the dashboard's bottleneck. Skip it: run the subquery ONCE and
        // surface all columns as `Text`, exactly like the `Statement` kind does.
        // Only relational subqueries short-circuit; DDL / statement-form have no
        // `DESCRIBE` to save, so delegate — and every non-opted-in caller keeps
        // the typed path via the trait default.
        let sql = normalize_sql(sql);
        self.refuse_session_state(sql)?;
        if classify(sql) != StatementKind::Subquery {
            return self.execute_query_full(sql).await;
        }
        let wrapped = format!("SELECT * FROM ({sql}) AS _q");
        let messages = self
            .client
            .lock()
            .await
            .simple_query(&wrapped)
            .await
            .map_err(|e| ConnectorError::QueryFailed(airhouse_query_failed(sql, &e)))?;
        Ok(typed_row_stream_from_messages(&messages))
    }

    /// The first row of `sql`, mirroring `execute_query`'s classification:
    /// a subquery is wrapped as `SELECT * FROM (\n{sql}\n) AS _q LIMIT 1` in
    /// one `simple_query`; DDL/DML runs and gives `None`; statement forms
    /// (`SHOW`, `EXPLAIN`, ...) run as-is and the first row is taken (both via
    /// `execute_query_full`, which makes the same split). `execute_query` did
    /// not split on `;`, and neither does this.
    #[tracing::instrument(
        target = "agentic_connector::query",
        name = "db.query",
        skip_all,
        err(level = "info", Display),
        fields(
            otel.name = %crate::telemetry::span_name(sql, "airhouse"),
            otel.kind = "client",
            db.system.name = "airhouse",
            db.operation.name = %crate::telemetry::operation_name(sql),
            db.query.text = %crate::telemetry::query_text(sql),
            oxy.db.method = "execute_query_first_row",
        )
    )]
    async fn execute_query_first_row(
        &self,
        sql: &str,
    ) -> Result<Option<Vec<TypedValue>>, ConnectorError> {
        self.refuse_session_state(sql)?;
        let Some(probe) = first_row_statement(sql) else {
            return crate::first_row_of(self.execute_query_full_untyped(sql).await?).await;
        };
        let messages = self
            .client
            .lock()
            .await
            .simple_query(&probe)
            .await
            .map_err(|e| ConnectorError::QueryFailed(airhouse_query_failed(sql, &e)))?;
        crate::first_row_of(typed_row_stream_from_messages(&messages)).await
    }

    /// Read the schema once per connection; a failure is not kept as the
    /// answer, so the next call tries again.
    async fn prepare_schema(&self) -> Result<(), ConnectorError> {
        self.schema
            .prepare(schema::fetch_schema(&self.client))
            .await
    }

    /// The schema [`prepare_schema`](DatabaseConnector::prepare_schema) read.
    /// Before one has succeeded this is an error — the last read's, or "not
    /// prepared" — never an empty schema.
    fn introspect_schema(&self) -> Result<SchemaInfo, ConnectorError> {
        self.schema.get()
    }
}

/// Column `i`'s stats from the single stats row of `execute_query`, whose
/// aliases are `c{i}_nc`, `c{i}_dc`, `c{i}_mn`, `c{i}_mx`, `c{i}_avg`, `c{i}_sd`.
/// A missing row or cell reads as zero counts and no bounds.
fn column_stats(
    i: usize,
    col: &str,
    data_type: Option<String>,
    r: Option<&tokio_postgres::SimpleQueryRow>,
) -> ColumnStats {
    // SimpleQueryRow::get requires &str, not &String.
    let k_nc = format!("c{i}_nc");
    let k_dc = format!("c{i}_dc");
    let k_mn = format!("c{i}_mn");
    let k_mx = format!("c{i}_mx");
    let k_avg = format!("c{i}_avg");
    let k_sd = format!("c{i}_sd");
    let null_count = r
        .and_then(|r| r.get(k_nc.as_str()).and_then(|s| s.parse().ok()))
        .unwrap_or(0u64);
    let distinct_count = r
        .and_then(|r| r.get(k_dc.as_str()).and_then(|s| s.parse().ok()))
        .unwrap_or(0u64);
    let min_v = text_to_cell(r.and_then(|r| r.get(k_mn.as_str())));
    let max_v = text_to_cell(r.and_then(|r| r.get(k_mx.as_str())));
    let mean = r.and_then(|r| r.get(k_avg.as_str()).and_then(|s| s.parse().ok()));
    let std_dev = r.and_then(|r| r.get(k_sd.as_str()).and_then(|s| s.parse().ok()));
    ColumnStats {
        name: col.to_string(),
        data_type,
        null_count,
        distinct_count: Some(distinct_count),
        min: Some(min_v),
        max: Some(max_v),
        mean,
        std_dev,
    }
}

/// The one-row probe for `sql`, or `None` when it is not a relational
/// subquery and cannot be wrapped.
fn first_row_statement(sql: &str) -> Option<String> {
    let sql = normalize_sql(sql);
    (classify(sql) == StatementKind::Subquery).then(|| crate::first_row_probe_sql(sql, " AS _q"))
}

/// Decode one row of the Airhouse simple-query result into [`TypedValue`]s.
///
/// Each column's string is parsed according to its pre-computed
/// [`ColumnSpec::data_type`]; NULL arrives as `None` and maps to
/// [`TypedValue::Null`].
fn parse_airhouse_row(
    row: &tokio_postgres::SimpleQueryRow,
    columns: &[ColumnSpec],
) -> Result<Vec<TypedValue>, TypedRowError> {
    let mut cells = Vec::with_capacity(columns.len());
    for col in columns {
        let cell = match row.get(col.name.as_str()) {
            None => TypedValue::Null,
            Some(text) => parse_cell(text, col)?,
        };
        cells.push(cell);
    }
    Ok(cells)
}

// ── Statement-form helpers ──────────────────────────────────────────────────
//
// `SHOW`, `EXPLAIN`, etc. return rows but cannot be wrapped in DESCRIBE or a
// subquery. The connector executes them directly via `simple_query` and
// these helpers shape the result. Column names come from the wire response;
// types are unknown so every cell is surfaced as `Text`.

fn collect_column_names(messages: &[SimpleQueryMessage]) -> Vec<String> {
    messages
        .iter()
        .find_map(|m| {
            if let SimpleQueryMessage::Row(r) = m {
                Some(
                    r.columns()
                        .iter()
                        .map(|c| c.name().to_string())
                        .collect::<Vec<_>>(),
                )
            } else {
                None
            }
        })
        .unwrap_or_default()
}

fn execution_result_from_messages(
    messages: &[SimpleQueryMessage],
    sample_limit: u64,
) -> ExecutionResult {
    let columns = collect_column_names(messages);

    let all_rows: Vec<QueryRow> = messages
        .iter()
        .filter_map(|m| match m {
            SimpleQueryMessage::Row(r) => {
                let cells = columns
                    .iter()
                    .map(|c| text_to_cell(r.get(c.as_str())))
                    .collect();
                Some(QueryRow(cells))
            }
            _ => None,
        })
        .collect();

    let total_row_count = all_rows.len() as u64;
    let truncated = total_row_count > sample_limit;
    let sample_rows = if truncated {
        all_rows.into_iter().take(sample_limit as usize).collect()
    } else {
        all_rows
    };

    // Statement-form results don't have a meaningful per-column statistics
    // story (no types, no aggregation semantics). Emit empty stats; the
    // sample rows + column names are the useful payload.
    let col_stats = columns
        .iter()
        .map(|name| ColumnStats {
            name: name.clone(),
            data_type: None,
            null_count: 0,
            distinct_count: None,
            min: None,
            max: None,
            mean: None,
            std_dev: None,
        })
        .collect();

    ExecutionResult {
        result: QueryResult {
            columns,
            rows: sample_rows,
            total_row_count,
            truncated,
        },
        summary: ResultSummary {
            row_count: total_row_count,
            columns: col_stats,
        },
    }
}

fn typed_row_stream_from_messages(messages: &[SimpleQueryMessage]) -> TypedRowStream {
    let column_names = collect_column_names(messages);
    let columns: Vec<ColumnSpec> = column_names
        .iter()
        .map(|name| ColumnSpec {
            name: name.clone(),
            data_type: agentic_core::result::TypedDataType::Text,
        })
        .collect();

    let rows: Vec<Result<Vec<TypedValue>, TypedRowError>> = messages
        .iter()
        .filter_map(|m| match m {
            SimpleQueryMessage::Row(r) => Some(Ok(column_names
                .iter()
                .map(|c| match r.get(c.as_str()) {
                    None => TypedValue::Null,
                    Some(text) => TypedValue::Text(text.to_string()),
                })
                .collect())),
            _ => None,
        })
        .collect();

    TypedRowStream::from_rows(columns, rows)
}

#[cfg(test)]
mod tests {
    use super::{AirhouseConnector, first_row_statement};
    use agentic_core::connector::ConnectorError;
    use std::time::Duration;

    /// A peer that accepts the TCP connection and never answers the startup
    /// message (a proxy holding a half-open connection, 2026-09-17): the connect
    /// ends at the limit, as a retryable connection error that names the cause.
    #[tokio::test]
    async fn a_connect_to_a_peer_that_never_answers_times_out() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let silent_peer = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });

        let mut config = tokio_postgres::Config::new();
        config.host("127.0.0.1").port(port).user("u").dbname("db");
        // The limit is what ends the attempt, so it is the code under test,
        // not a wait; the outer guard only keeps a regression from hanging.
        let result = tokio::time::timeout(
            Duration::from_secs(30),
            AirhouseConnector::connect_with(&config, Duration::from_millis(200)),
        )
        .await
        .expect("the connect must end at its own limit");

        match result {
            Err(ConnectorError::ConnectionError(msg)) => {
                assert!(msg.contains("timed out"), "{msg}");
                assert!(msg.contains("Retry"), "{msg}");
            }
            Ok(_) => panic!("connected to a peer that never answers"),
            Err(other) => panic!("expected a ConnectionError, got {other:?}"),
        }
        silent_peer.abort();
    }

    /// The bound is the tenant client's 30 s.
    #[test]
    fn the_bound_is_thirty_seconds() {
        assert_eq!(super::CONNECT_TIMEOUT, Duration::from_secs(30));
    }

    #[test]
    fn first_row_probe_is_wrapped_limited_and_survives_a_trailing_comment() {
        assert_eq!(
            first_row_statement("SELECT max(ts) FROM t;").as_deref(),
            Some("SELECT * FROM (\nSELECT max(ts) FROM t\n) AS _q LIMIT 1")
        );
        let sql = first_row_statement("SELECT ts FROM t ORDER BY ts DESC -- newest").unwrap();
        assert_eq!(
            sql,
            "SELECT * FROM (\nSELECT ts FROM t ORDER BY ts DESC -- newest\n) AS _q LIMIT 1"
        );
        assert!(sql.ends_with(") AS _q LIMIT 1"));
    }

    #[test]
    fn first_row_probe_leaves_statement_forms_alone() {
        assert_eq!(first_row_statement("SHOW TABLES"), None);
        assert_eq!(first_row_statement("DROP TABLE t"), None);
        // A script led by a non-SELECT is not wrapped (DdlDml, run as a whole,
        // no rows), exactly as `execute_query` classified it.
        assert_eq!(
            first_row_statement("SET threads = 1; SELECT max(ts) FROM t"),
            None
        );
    }
}
