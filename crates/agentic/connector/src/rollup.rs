//! Pre-aggregation (rollup) IO: reading a rollup's Parquet through an
//! in-memory DuckDB, and writing a pulled rollup to Parquet.
//!
//! Out of `agentic_semantic::preagg` in domain R6, so the semantic compile
//! names no engine: agentic-semantic decides *which* rollup answers a query
//! and the SQL that reads it (`CompiledQuery::Preaggregation`), and this
//! module runs that SQL. The domains reach it through their own ports
//! (`agentic_analytics::preagg_exec::RollupReader`,
//! `agentic_automation::ports::RollupReads`,
//! `oxy_preagg::warehouse::RollupParquetWriter`), whose adapters sit above
//! both crates; a surface or `oxy-workspace-runtime` calls it directly.

use std::fmt;
use std::path::Path;
use std::sync::{Mutex, OnceLock, RwLock};

use agentic_core::result::{CellValue, QueryRow};
use serde_json::Value;

mod value;

/// Where the Parquet a rollup SQL reads lives, as this module needs it.
///
/// `oxy_airlayer_compat::query::compile::PreaggSource` in this crate's own terms: the
/// semantic crate is beside this one, so neither names the other, and the
/// caller that holds a `PreaggSource` maps it. The blob arm carries only what
/// the connection is prepared with; the `s3://` URI is already in the SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollupSource<'a> {
    /// A file in this node's own cache directory.
    Local(&'a Path),
    /// Read in place from the blob store over DuckDB's `httpfs`.
    Blob {
        region: Option<&'a str>,
        endpoint_url: Option<&'a str>,
    },
}

impl RollupSource<'_> {
    fn local_path(&self) -> Option<&Path> {
        match self {
            Self::Local(path) => Some(path),
            Self::Blob { .. } => None,
        }
    }
}

/// A rollup read or write that failed. Renders as `agentic_semantic`'s
/// `SemanticError::Runtime` did (`runtime error: …`), so every message a
/// caller logs or returns reads as it did before the move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollupError(String);

impl RollupError {
    pub(crate) fn runtime(message: String) -> Self {
        Self(message)
    }

    /// The message without the `runtime error: ` prefix.
    pub fn message(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RollupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "runtime error: {}", self.0)
    }
}

impl std::error::Error for RollupError {}

/// Process-wide primary connection used to seed cheap per-call clones for
/// preagg reads. Opening a fresh `Connection::open_in_memory()` per request
/// dominates the cache-hit query path (~30–40ms cold); `try_clone()` on a
/// long-lived primary brings that down to sub-millisecond.
///
/// The primary holds no schema and no preloaded tables — every preagg SQL
/// has its own `read_parquet('...')` call, so clones are independent.
static PRIMARY_DUCKDB: OnceLock<Mutex<duckdb::Connection>> = OnceLock::new();

/// Return a fresh DuckDB connection cloned from the long-lived primary.
/// Use this for any per-request DuckDB work tied to preagg reads so we
/// don't pay the in-memory-DB open cost on every query.
fn pooled_duckdb_connection() -> Result<duckdb::Connection, RollupError> {
    let primary = PRIMARY_DUCKDB.get_or_init(|| {
        Mutex::new(
            // Bounded (`oxy_duckdb_limits`): this one instance serves every
            // preagg read of the process, through its clones.
            oxy_duckdb_limits::open_in_memory()
                .expect("open primary in-memory DuckDB connection for preagg pool"),
        )
    });
    let guard = primary
        .lock()
        .expect("preagg DuckDB primary mutex poisoned");
    guard
        .try_clone()
        .map_err(|e| RollupError::runtime(format!("DuckDB try_clone failed: {e}")))
}

/// Scopes this feature's S3 secret.
///
/// Note the scope is the process, not the connection: every connection here is
/// a `try_clone` of one long-lived primary, and DuckDB stores secrets per
/// database instance — so each `CREATE OR REPLACE SECRET` mutates state shared
/// by every concurrent rollup read. Harmless while one process reads one
/// bucket with one credential chain, which is the only shape today; a distinct
/// name is what keeps a second S3-using feature on this pool from silently
/// replacing it.
const PREAGG_S3_SECRET: &str = "oxy_preagg_s3";

/// Ready a connection for the source it is about to read.
///
/// A local file needs nothing — the whole point of the fast path. A blob
/// source needs `httpfs` and an S3 secret, using the recipe
/// [`crate::duckdb`]'s S3 mirror already relies on
/// (`oxy_config::duckdb_s3`) so the two cannot drift.
///
/// `INSTALL httpfs` reaches the network the first time a machine runs it. A
/// failure here is an error rather than a silent skip, and every caller of a
/// rollup read now catches that error and re-runs the warehouse SQL the
/// `CompiledQuery::Preaggregation` variant carries — see
/// `oxy_api_semantic::semantic::execute_semantic_query`, the analytics executing handler,
/// `metric_tree_runner`, and the builder's `semantic_query` tool. Returning
/// zero rows here instead would be indistinguishable from a rollup that
/// genuinely has none, which is why this reports rather than degrades.
fn prepare_connection(
    conn: &duckdb::Connection,
    source: RollupSource<'_>,
) -> Result<(), RollupError> {
    let RollupSource::Blob {
        region,
        endpoint_url,
    } = source
    else {
        return Ok(());
    };
    let exec = |stmt: &str| {
        conn.execute_batch(stmt).map_err(|e| {
            RollupError::runtime(format!(
                "DuckDB could not be prepared to read the pre-aggregation blob store ({stmt}): {e}"
            ))
        })
    };

    // Three lifetimes, not one. `INSTALL`/`LOAD` and the secret live on the
    // DuckDB INSTANCE that every pooled connection clones, so they are
    // process-wide; the `SET http_timeout` / `http_retries` bounds are session
    // settings and have to be re-applied on each connection. Getting that last
    // part wrong is what keeps an unreachable endpoint from running at DuckDB's
    // 30s-times-4 default per range request.
    let (extensions, rest): (Vec<String>, Vec<String>) = oxy_config::duckdb_s3::s3_setup_sql(
        PREAGG_S3_SECRET,
        region,
        endpoint_url,
        // Every caller of a rollup read re-runs the warehouse SQL when this
        // path errors, so a tripped bound costs a slower answer rather than a
        // failed one — which is what buys the tight ceiling. See
        // `S3ReadBounds`.
        oxy_config::duckdb_s3::S3ReadBounds::WITH_FALLBACK,
    )
    .into_iter()
    .partition(|stmt| stmt.starts_with("INSTALL") || stmt.starts_with("LOAD"));

    if HTTPFS_READY.get().is_none() {
        // `INSTALL httpfs` reaches the network on a pod's first ever call.
        for stmt in &extensions {
            exec(stmt)?;
        }
        // Armed HERE, not after the whole setup. The statements below can fail
        // — a `CREATE SECRET` whose credential chain resolves to nothing does —
        // and the `?` on that failure used to return before this line, so the
        // network-touching `INSTALL` was re-run on every read for as long as
        // the condition lasted.
        let _ = HTTPFS_READY.set(());
    }

    // `CREATE OR REPLACE SECRET` is not the cheap local statement it looks
    // like: `PROVIDER credential_chain` is validated EAGERLY (the same fact
    // `da9075c6` established for the S3 mirror's probe), so re-issuing it per
    // read resolves the whole provider chain inside the read path on every
    // query. It is instance-scoped like the extensions, so it is issued once
    // per distinct config — and keyed by that config rather than a bare
    // `OnceLock`, so a workspace that changes region or endpoint re-issues on
    // its next read instead of being stuck with the old credential.
    //
    // Caching it is only safe because the statement carries `REFRESH true`:
    // eager resolution means the secret holds the session token the chain
    // produced at creation, and on IRSA / IMDS that expires in about an hour.
    // The per-read re-issue this replaced was hiding that. See `s3_setup_sql`.
    let fingerprint = format!("{}|{}", region.unwrap_or(""), endpoint_url.unwrap_or(""));
    // Double-checked: the steady state — the secret is already this config's,
    // and only the two `SET`s run — takes the SHARED lock, so concurrent reads
    // do not serialize on a process-wide mutex through DuckDB execution.
    if S3_SECRET_APPLIED
        .read()
        .expect("preagg S3 secret fingerprint lock poisoned")
        .as_deref()
        == Some(fingerprint.as_str())
    {
        for stmt in &rest {
            if stmt.starts_with("CREATE OR REPLACE SECRET") {
                continue;
            }
            exec(stmt)?;
        }
        return Ok(());
    }

    // Issuing path only. The write guard is held ACROSS the statement rather
    // than taken after it: a read-then-write would let two threads with
    // different configs finish in the opposite order and leave the recorded
    // fingerprint naming a secret the instance does not have — unreachable with
    // one config per process, but the fingerprint now PERSISTS the loser, where
    // the old per-read `CREATE OR REPLACE` merely raced and recovered. Re-check
    // under the write lock, since another thread may have issued it while this
    // one waited.
    let mut applied = S3_SECRET_APPLIED
        .write()
        .expect("preagg S3 secret fingerprint lock poisoned");
    let secret_applied = applied.as_deref() == Some(fingerprint.as_str());

    for stmt in &rest {
        if secret_applied && stmt.starts_with("CREATE OR REPLACE SECRET") {
            continue;
        }
        exec(stmt)?;
    }
    if !secret_applied {
        *applied = Some(fingerprint);
    }
    Ok(())
}

/// Set once `httpfs` has been installed and loaded on the shared DuckDB
/// instance, so the network-touching half of the setup runs once per process
/// rather than once per query.
static HTTPFS_READY: OnceLock<()> = OnceLock::new();

/// `region|endpoint` the process-wide S3 secret was last created from, or
/// `None` before the first blob read — see `prepare_connection` for why the
/// secret is not re-issued per read, and why this is a fingerprint rather than
/// a `OnceLock<()>`.
static S3_SECRET_APPLIED: RwLock<Option<String>> = RwLock::new(None);

/// A pooled connection already prepared for `source` — the only shape the
/// reads below use, so nothing holds a connection that hasn't been taught to
/// read `s3://`. Private since domain R6: a caller asks for a read or a write
/// ([`write_preagg_parquet`]), never for the connection.
fn prepared_duckdb_connection(source: RollupSource<'_>) -> Result<duckdb::Connection, RollupError> {
    check_local_file(source)?;
    let conn = pooled_duckdb_connection()?;
    prepare_connection(&conn, source)?;
    Ok(conn)
}

/// Guard against a local file that vanished between compile and execute, so
/// the failure names the cache rather than surfacing as a cryptic DuckDB
/// error. A blob source has no local file by design.
fn check_local_file(source: RollupSource<'_>) -> Result<(), RollupError> {
    if let Some(path) = source.local_path()
        && !path.is_file()
    {
        return Err(RollupError::runtime(format!(
            "Parquet cache file not found: {}",
            path.display()
        )));
    }
    Ok(())
}

/// Execute a re-aggregation SQL query against an in-memory DuckDB instance.
///
/// `preagg_sql` is produced by `oxy_airlayer_compat::preagg::generate_reagg_sql` and reads
/// its Parquet via `read_parquet('...')` — a local path or an `s3://` URI,
/// depending on `source`. The blob case reads the object in place over
/// `httpfs`; DuckDB pushes projections and filters down, so this is a scan of
/// what the query needs rather than a download of the whole rollup.
pub fn execute_preagg_sql(
    preagg_sql: &str,
    source: RollupSource<'_>,
) -> Result<Value, RollupError> {
    let conn = prepared_duckdb_connection(source)?;

    let mut stmt = conn
        .prepare(preagg_sql)
        .map_err(|e| RollupError::runtime(format!("DuckDB prepare failed: {e}")))?;

    let mut duckdb_rows = stmt
        .query([])
        .map_err(|e| RollupError::runtime(format!("DuckDB query failed: {e}")))?;

    let columns: Vec<String> = duckdb_rows
        .as_ref()
        .map(|r| r.column_names().iter().map(|s| s.to_string()).collect())
        .unwrap_or_default();

    let mut json_rows: Vec<Value> = Vec::new();
    loop {
        match duckdb_rows.next() {
            Ok(Some(row)) => {
                let mut obj = serde_json::Map::new();
                for (i, col) in columns.iter().enumerate() {
                    obj.insert(col.clone(), value::to_json(row.get_ref_unwrap(i)));
                }
                json_rows.push(Value::Object(obj));
            }
            Ok(None) => break,
            Err(e) => return Err(RollupError::runtime(format!("DuckDB row error: {e}"))),
        }
    }

    let row_count = json_rows.len();
    Ok(serde_json::json!({
        "columns": columns,
        "rows": json_rows,
        "row_count": row_count,
        "truncated": false,
    }))
}

/// Typed variant of [`execute_preagg_sql`] that returns `QueryRow`s directly —
/// no intermediate `serde_json::Value` per cell — and applies a sample limit
/// at the SQL level so DuckDB stops scanning early.
///
/// Returns `(columns, sample_rows, total_row_count)`. `sample_rows.len()` is
/// `min(total_row_count, sample_limit)`. Callers derive `truncated` by
/// comparing the two.
///
/// **Sample first, count only if the sample filled up.** The caller wants
/// `sample_limit` rows, so that is the only query that always runs; DuckDB
/// stops scanning once the `LIMIT` is satisfied. A short result *is* its own
/// count, so the common case — a rollup narrower than the limit — costs one
/// pass and never materialises a row nobody asked for. Only a result that hits
/// the limit pays a `COUNT(*)`, which on a local source reads Parquet metadata
/// and on a blob source is a second trip.
///
/// The tempting shape here is a `CREATE TEMP TABLE … AS (preagg_sql)` so the
/// count and the sample share one remote scan. Don't: the primary connection
/// holds a bounded `memory_limit` (an eighth of the container's memory,
/// `oxy_duckdb_limits`) shared by every concurrent read, and a temp table that
/// outgrows it spills to disk or fails, and hitting `memory_limit` falls back
/// to the warehouse — which means a big rollup would pay a full remote scan
/// *and* a full warehouse query and silently drop off the fast path for good.
pub fn execute_preagg_sql_typed(
    preagg_sql: &str,
    source: RollupSource<'_>,
    sample_limit: u64,
) -> Result<(Vec<String>, Vec<QueryRow>, u64), RollupError> {
    let conn = prepared_duckdb_connection(source)?;

    let limited_sql = format!("SELECT * FROM ({preagg_sql}) LIMIT {sample_limit}");
    let mut stmt = conn
        .prepare(&limited_sql)
        .map_err(|e| RollupError::runtime(format!("DuckDB prepare failed: {e}")))?;

    let mut duckdb_rows = stmt
        .query([])
        .map_err(|e| RollupError::runtime(format!("DuckDB query failed: {e}")))?;

    let columns: Vec<String> = duckdb_rows
        .as_ref()
        .map(|r| r.column_names().iter().map(|s| s.to_string()).collect())
        .unwrap_or_default();

    let mut rows: Vec<QueryRow> = Vec::new();
    loop {
        match duckdb_rows.next() {
            Ok(Some(row)) => {
                let cells: Vec<CellValue> = (0..columns.len())
                    .map(|i| value::to_cell(row.get_ref_unwrap(i)))
                    .collect();
                rows.push(QueryRow(cells));
            }
            Ok(None) => break,
            Err(e) => return Err(RollupError::runtime(format!("DuckDB row error: {e}"))),
        }
    }

    let sampled = rows.len() as u64;
    let total_row_count = if sampled < sample_limit {
        // Below the limit, the sample is the population — nothing left to count.
        sampled
    } else {
        let count_sql = format!("SELECT COUNT(*) FROM ({preagg_sql})");
        conn.query_row(&count_sql, [], |row| row.get::<_, i64>(0))
            .map_err(|e| RollupError::runtime(format!("DuckDB count failed: {e}")))? as u64
    };

    Ok((columns, rows, total_row_count))
}

/// Write the result of `preagg_sql` (which `read_parquet(...)`s from the
/// rollup cache) into `dest_path` as a Parquet file via DuckDB's
/// `COPY ... TO ... (FORMAT PARQUET)`. Keeps every byte inside DuckDB so
/// we never round-trip rows through Rust just to serialize them again.
///
/// The IDE's Run button (`oxy_api_semantic::semantic`), moved here with the
/// connection it needs in domain R6. Its errors are that handler's text,
/// unchanged, which is why they are a `String`.
pub fn write_preagg_parquet(
    preagg_sql: &str,
    source: RollupSource<'_>,
    dest_path: &Path,
) -> Result<(), String> {
    // Same two-tier source as any other rollup read: a local file has to be
    // there, a blob source is read in place and has nothing to stat.
    let conn =
        prepared_duckdb_connection(source).map_err(|e| format!("preagg duckdb pool: {e}"))?;
    let dest = dest_path
        .to_str()
        .ok_or_else(|| "non-UTF8 dest path".to_string())?
        .replace('\'', "''");
    let trimmed = preagg_sql.trim().trim_end_matches(';');
    let sql = format!("COPY ({trimmed}) TO '{dest}' (FORMAT PARQUET)");
    conn.execute_batch(&sql)
        .map_err(|e| format!("DuckDB parquet write failed: {e}"))?;
    Ok(())
}

/// Write a warehouse result to a Parquet file at `path`: the local half of
/// pulling a rollup (`oxy_preagg::warehouse::pull_rollup` reads the rows, through its
/// `RollupParquetWriter` port).
/// Returns `true` if the file was written, `false` if the result had no rows.
/// Chunked so a large rollup is not held in memory several times over
/// (`parquet_write`).
pub use parquet_write::write_result_to_parquet;

mod parquet_write;

#[cfg(test)]
mod tests {
    use super::*;

    /// The `SET http_timeout` / `SET http_retries` bounds are only worth
    /// anything if the linked DuckDB accepts them. A rejected statement is not
    /// a soft failure here: `prepare_connection` turns it into an error, so
    /// EVERY blob read would fall back to the warehouse and the rollup tier
    /// would quietly stop existing. The setting names are httpfs's, not the
    /// core engine's, so a DuckDB bump is exactly when this could break.
    ///
    /// `INSTALL httpfs` needs the network on a machine that has never run it;
    /// skip rather than fail there, since the thing under test is whether the
    /// SETs are accepted, not whether CI has egress.
    ///
    /// `CREATE SECRET ... PROVIDER credential_chain` is validated eagerly:
    /// DuckDB walks the chain at create time and rejects the statement when it
    /// finds no credentials. That is a property of the machine, not of the SQL
    /// — CI runners have no AWS identity — so a validation failure is skipped
    /// the same way, while any other rejection (a parser or binder error, i.e.
    /// the syntax drifting under a DuckDB bump) still fails.
    #[test]
    fn the_linked_duckdb_accepts_the_http_bounds() {
        let conn = pooled_duckdb_connection().expect("pooled connection");
        if conn.execute_batch("INSTALL httpfs; LOAD httpfs").is_err() {
            eprintln!("skipping: httpfs unavailable (no network / no cached extension)");
            return;
        }
        for bounds in [
            oxy_config::duckdb_s3::S3ReadBounds::WITH_FALLBACK,
            oxy_config::duckdb_s3::S3ReadBounds::NO_FALLBACK,
        ] {
            for stmt in oxy_config::duckdb_s3::s3_setup_sql("preagg_probe_s3", None, None, bounds) {
                // BOTH execution modes, because the recipe's two callers do not
                // agree on one: this module runs `execute_batch`, and the S3
                // mirror in `connector::duckdb` runs `conn.execute(stmt, [])`,
                // which is stricter — it takes a single statement and refuses
                // one that returns rows. Probing only the looser API would let
                // a statement that the mirror cannot run pass here.
                for result in [
                    conn.execute_batch(&stmt),
                    conn.execute(&stmt, []).map(|_| ()),
                ] {
                    if let Err(e) = result {
                        let msg = e.to_string();
                        assert!(
                            msg.contains("Secret Validation Failure"),
                            "DuckDB rejected {stmt:?}: {msg}"
                        );
                        eprintln!("skipping secret check: no credentials on this machine ({msg})");
                    }
                }
            }
        }
    }

    #[test]
    fn test_execute_preagg_sql_parquet_not_found() {
        let result = execute_preagg_sql(
            "SELECT * FROM read_parquet('/does/not/exist.parquet')",
            RollupSource::Local(Path::new("/does/not/exist.parquet")),
        );
        assert!(result.is_err(), "missing parquet should error");
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("not found"),
            "error should mention 'not found': {err}"
        );
    }
}
