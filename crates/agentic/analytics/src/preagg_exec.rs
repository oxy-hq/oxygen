//! The rollup tier's port: reading a `SolutionPayload::Preaggregation` (FSM)
//! or a [`RollupPlan`] (react) from the rollup's Parquet.
//!
//! The read itself is `agentic_connector::rollup` (out of
//! `agentic_semantic::preagg` in domain R6), infrastructure this domain may
//! not name. It reaches a run through [`Rollups`], which pairs the compile's
//! [`PreaggContext`] with a [`RollupReader`]: a run with a rollup tier has a
//! reader by construction, and one without serves nothing from a rollup. The
//! adapter, which runs the blocking DuckDB read on a blocking thread, is
//! `agentic_pipeline::rollup_reads::DuckDbRollupReader`.
//!
//! What stays here is the shape of the answer ([`rollup_execution_result`]):
//! the reader samples with a `LIMIT` pushed into the SQL, and only a sample
//! that fills the limit pays for a separate `COUNT(*)`, which is what lets the
//! interpreting prompt and the UI report the true cardinality and badge the
//! result as truncated.

use std::sync::Arc;

use agentic_core::connector::{ColumnStats, ExecutionResult, ResultSummary};
use agentic_core::result::{QueryResult, QueryRow};
use async_trait::async_trait;
use oxy_airlayer_compat::query::compile::{PreaggContext, PreaggSource};

/// A rollup that covers one query: the DuckDB SQL and the Parquet it reads.
#[derive(Debug, Clone)]
pub struct RollupPlan {
    pub sql: String,
    pub source: PreaggSource,
}

/// Reads a rollup: up to `limit` rows of `plan`, plus the true total row
/// count. In production an in-memory DuckDB over its Parquet
/// (`agentic_pipeline::rollup_reads`); a seam so tests need no Parquet.
///
/// An `Err` is never an answer: every caller falls back to the warehouse SQL
/// the compile carried alongside the plan.
#[async_trait]
pub trait RollupReader: Send + Sync {
    async fn read(&self, plan: RollupPlan, limit: u64) -> Result<ExecutionResult, String>;
}

/// What a rollup read answers on a run with no rollup tier, which has no
/// reader: a rollup payload that reached such a run (resumed under a host
/// without one) is refused, never read some other way.
pub(crate) const NO_ROLLUP_READER: &str = "this run has no rollup reader";

/// The FSM's rollup read: `(preagg_sql, source)`, as a
/// `SolutionPayload::Preaggregation` carries them, through the run's reader,
/// up to `limit` rows. A run with no rollup tier answers [`NO_ROLLUP_READER`],
/// which every caller treats as any failed read: it falls back to the
/// warehouse SQL the payload carried.
pub(crate) async fn read_rollup(
    rollups: &Option<Rollups>,
    (sql, source): (String, PreaggSource),
    limit: u64,
) -> Result<ExecutionResult, String> {
    let Some(rollups) = rollups else {
        return Err(NO_ROLLUP_READER.to_string());
    };
    rollups.reader.read(RollupPlan { sql, source }, limit).await
}

/// A run's rollup tier: where to look for a rollup, and how to read one.
#[derive(Clone)]
pub struct Rollups {
    pub(crate) context: PreaggContext,
    pub(crate) reader: Arc<dyn RollupReader>,
}

impl Rollups {
    pub fn new(context: PreaggContext, reader: Arc<dyn RollupReader>) -> Self {
        Self { context, reader }
    }

    /// The compile's rollup short-circuit.
    pub fn context(&self) -> &PreaggContext {
        &self.context
    }
}

/// A rollup read as an [`ExecutionResult`]: `columns` and the `rows` sampled,
/// out of `total_row_count`.
///
/// DuckDB on-the-fly stats are out of scope for the cache read path, so each
/// column gets one entry with type-less defaults: downstream consumers that
/// expect `summary.columns.len() == columns.len()` (Execution Analytics tab,
/// validator) must not panic.
pub fn rollup_execution_result(
    columns: Vec<String>,
    rows: Vec<QueryRow>,
    total_row_count: u64,
) -> ExecutionResult {
    let truncated = (rows.len() as u64) < total_row_count;

    let summary = ResultSummary {
        row_count: total_row_count,
        columns: columns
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
            .collect(),
    };

    ExecutionResult {
        result: QueryResult {
            columns,
            rows,
            total_row_count,
            truncated,
        },
        summary,
    }
}

/// The engine the pipeline's adapter runs, for this crate's tests:
/// `agentic-connector` is a dev-dependency here, never a normal one.
#[cfg(test)]
pub(crate) struct DuckDbRollupsForTests;

#[cfg(test)]
#[async_trait]
impl RollupReader for DuckDbRollupsForTests {
    async fn read(&self, plan: RollupPlan, limit: u64) -> Result<ExecutionResult, String> {
        let (columns, rows, total) = agentic_core::hub_task::spawn_blocking_with_hub(move || {
            let source = match &plan.source {
                PreaggSource::Local(path) => agentic_connector::rollup::RollupSource::Local(path),
                PreaggSource::Blob { config, .. } => {
                    agentic_connector::rollup::RollupSource::Blob {
                        region: config.region.as_deref(),
                        endpoint_url: config.endpoint_url.as_deref(),
                    }
                }
            };
            agentic_connector::rollup::execute_preagg_sql_typed(&plan.sql, source, limit)
        })
        .await
        .map_err(|e| format!("preagg task panicked: {e}"))?
        .map_err(|e| e.to_string())?;
        Ok(rollup_execution_result(columns, rows, total))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fail closed: a rollup payload on a run with no rollup tier is refused,
    /// so the caller takes the warehouse, never an empty answer.
    #[tokio::test]
    async fn a_run_without_a_rollup_tier_reads_nothing() {
        let plan = (
            "SELECT 1".to_string(),
            PreaggSource::Local("/no/rollup.parquet".into()),
        );
        let refused = read_rollup(&None, plan, 10)
            .await
            .expect_err("no reader, no rows");
        assert_eq!(refused, NO_ROLLUP_READER);
    }
}

/// The tests' `RollupManifests`: it reads the process-wide state dir the way
/// `oxy_workspace_runtime::preagg_context::StateDirRollups` does, so the
/// fixtures that write there are found. The adapter itself sits in a crate
/// that depends on this one, so a test here cannot take it; its own tests
/// are beside it.
///
/// Here, under `preagg_exec`, because a react test names it and
/// `react_boundary_guard` allows react this module.
#[cfg(test)]
pub(crate) mod test_rollups {
    use std::path::PathBuf;

    use oxy_airlayer_compat::query::RollupManifests;

    pub(crate) struct StateDirRollups;

    impl RollupManifests for StateDirRollups {
        fn manifest(
            &self,
            workspace_id: uuid::Uuid,
        ) -> Option<oxy_airlayer_compat::preagg::LocalManifest> {
            let cache_dir = oxy_shared::state_dir::get_airlayer_cache_dir(workspace_id);
            let content = std::fs::read_to_string(cache_dir.join("manifest.json")).ok()?;
            serde_json::from_str(&content).ok()
        }

        fn local_file(&self, workspace_id: uuid::Uuid, file_name: &str) -> Option<PathBuf> {
            let local = oxy_shared::state_dir::get_airlayer_cache_dir(workspace_id).join(file_name);
            local.is_file().then_some(local)
        }
    }
}
