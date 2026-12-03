//! The warehouse half of a rollup build: run a build plan's statements and pull
//! a built rollup back, through the workspace's connector.
//!
//! Up from `agentic_semantic::preagg` (2026-11-26), whose only callers were
//! here ([`crate::rebuild`]), so the semantic helpers need not depend on the
//! connector crate (`internal-docs/crate-tiers.md`). The plan itself stays
//! there. The local Parquet write is `agentic_connector::rollup` since domain
//! R6, which this crate (a domain) may not name: it writes through the
//! [`RollupParquetWriter`] port, which `oxy-api-semantic` implements.

use std::path::Path;
use std::sync::Arc;

use agentic_core::connector::DatabaseConnector;
use agentic_core::result::QueryResult;
use oxy_airlayer_compat::query::error::SemanticError;

/// Writes a pulled rollup to a Parquet file: the local half of
/// [`pull_rollup`]. A port because the engine (`agentic_connector::rollup`) is
/// infrastructure; `oxy-api-semantic`'s `DuckDbRollupParquet` is the adapter,
/// handed to a cycle on [`crate::worker_config::PreaggWorkerConfig::parquet`].
pub trait RollupParquetWriter: Send + Sync {
    /// Write `result` to `path`. `Ok(true)` when the file was written,
    /// `Ok(false)` and no file when the result has no rows.
    fn write(&self, result: &QueryResult, path: &Path) -> Result<bool, SemanticError>;
}

/// Execute all statements in a `BuildPlan` against a warehouse connector.
pub async fn execute_build_plan(
    connector: &Arc<dyn DatabaseConnector>,
    plan: &oxy_airlayer_compat::preagg::BuildPlan,
) -> Result<(), SemanticError> {
    let run = async |stmt: &String| -> Result<(), SemanticError> {
        connector.execute_statement(stmt).await.map_err(|e| {
            SemanticError::Runtime(format!("build plan statement failed: {e}\nSQL: {stmt}"))
        })?;
        Ok(())
    };

    // Three phases, and the order is load-bearing. `prelude_len` statements
    // create the schema and `__manifest`; `migrations` ALTER that table; the
    // rest write to it. Run in any other order the migrations are DDL against
    // a table that does not exist yet, and the writes hit a manifest missing
    // the columns they set.
    let prelude_len = plan.prelude_len.min(plan.statements.len());
    for stmt in &plan.statements[..prelude_len] {
        run(stmt).await?;
    }
    // Best-effort by contract: on a manifest that already has the columns
    // these are EXPECTED to fail, and not every dialect can express
    // `ADD COLUMN IF NOT EXISTS`. A real problem surfaces on the write below.
    for stmt in &plan.migrations {
        if let Err(e) = run(stmt).await {
            tracing::debug!(error = %e, "manifest migration declined (expected when already applied)");
        }
    }
    for stmt in &plan.statements[prelude_len..] {
        run(stmt).await?;
    }
    Ok(())
}

/// Download a single pre-aggregation rollup from the warehouse into a Parquet file.
///
/// Returns `true` if the file was written, `false` if the rollup had no rows
/// (caller should skip `crate::local_cache::hot_swap_parquet` in that case).
/// `writer` writes the file ([`RollupParquetWriter`]).
/// Writes to `temp_path`. Call `hot_swap_parquet` after to atomically rename it
/// to the final path.
/// Maximum number of rows `pull_rollup` will materialise into the local
/// Parquet cache in a single pass. The pull still buffers every row of the
/// result in memory; the Parquet write no longer renders them all into one SQL
/// statement (`agentic_connector::rollup::write_result_to_parquet` inserts them
/// in chunks), so its peak is the result plus one chunk rather than several
/// copies of the rollup. When this trips, the rollup is too large for a
/// buffered pull — surface a clear error so operators size their
/// pre-aggregations down until the pull streams too.
pub const PULL_ROLLUP_ROW_LIMIT: u64 = 500_000;

pub async fn pull_rollup(
    connector: &Arc<dyn DatabaseConnector>,
    writer: &dyn RollupParquetWriter,
    table_name: &str,
    temp_path: &Path,
) -> Result<bool, SemanticError> {
    let sql = format!("SELECT * FROM {table_name}");
    let result = connector
        .execute_query(&sql, PULL_ROLLUP_ROW_LIMIT)
        .await
        .map_err(|e| SemanticError::Runtime(format!("pull failed for {table_name}: {e}")))?;

    if result.result.truncated {
        return Err(SemanticError::Runtime(format!(
            "pull_rollup: rollup {table_name} exceeds PULL_ROLLUP_ROW_LIMIT ({PULL_ROLLUP_ROW_LIMIT} rows). \
             The pull buffers every row in memory; reduce the rollup's grain."
        )));
    }

    writer.write(&result.result, temp_path)
}

/// The production engine behind [`RollupParquetWriter`], for this crate's own
/// rebuild tests: `agentic-connector` is a dev-dependency here, never a normal
/// one.
#[cfg(test)]
pub(crate) struct DuckDbParquetForTests;

#[cfg(test)]
impl RollupParquetWriter for DuckDbParquetForTests {
    fn write(&self, result: &QueryResult, path: &Path) -> Result<bool, SemanticError> {
        agentic_connector::rollup::write_result_to_parquet(result, path)
            .map_err(|e| SemanticError::Runtime(e.message().to_string()))
    }
}
