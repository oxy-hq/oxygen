//! The adapters behind the two domains' rollup ports: analytics'
//! [`RollupReader`] (typed rows, sampled) and automation's [`RollupReads`]
//! (the reader's JSON), both over `agentic_connector::rollup`, the in-memory
//! DuckDB that reads a rollup's Parquet.
//!
//! Here, not in the domains, because the engine is infrastructure beside them
//! (out of `agentic_semantic::preagg` in domain R6); the pipeline is the
//! agentic composition, one tier above both. Each read runs on a blocking
//! thread with the caller's Sentry hub (`spawn_blocking_with_hub`), as the
//! domains ran it before the port: on a blob source the read goes over the
//! network, and DuckDB's own `http_timeout` / `http_retries` bound it
//! (`oxy_shared::duckdb_s3::s3_setup_sql`).
//!
//! [`rollups`] is what every analytics run this crate starts is handed, and
//! [`crate::bi_queries::step_ports`] carries [`DuckDbRollupReads`] to every
//! automation step.

use std::sync::Arc;

use agentic_analytics::{RollupPlan, RollupReader, Rollups, rollup_execution_result};
use agentic_automation::ports::{RollupReadError, RollupReads};
use agentic_connector::rollup::RollupSource;
use agentic_core::connector::ExecutionResult;
use agentic_core::hub_task::spawn_blocking_with_hub;
use async_trait::async_trait;
use oxy_airlayer_compat::query::compile::{PreaggContext, PreaggSource};
use serde_json::Value;

/// `source` in the engine's terms: the semantic crate and the connector crate
/// sit side by side, so neither names the other.
fn rollup_source(source: &PreaggSource) -> RollupSource<'_> {
    match source {
        PreaggSource::Local(path) => RollupSource::Local(path),
        PreaggSource::Blob { config, .. } => RollupSource::Blob {
            region: config.region.as_deref(),
            endpoint_url: config.endpoint_url.as_deref(),
        },
    }
}

/// The platform's rollup short-circuit with the reader that serves it: what an
/// analytics run takes as its `preagg`. `None` stays `None`, a run with no
/// rollup tier.
pub fn rollups(context: Option<PreaggContext>) -> Option<Rollups> {
    context.map(|context| Rollups::new(context, Arc::new(DuckDbRollupReader)))
}

/// Analytics' rollup reads: up to `limit` rows, and the true count only when
/// the sample fills the limit (`execute_preagg_sql_typed`).
pub struct DuckDbRollupReader;

#[async_trait]
impl RollupReader for DuckDbRollupReader {
    async fn read(&self, plan: RollupPlan, limit: u64) -> Result<ExecutionResult, String> {
        let (columns, rows, total_row_count) = spawn_blocking_with_hub(move || {
            agentic_connector::rollup::execute_preagg_sql_typed(
                &plan.sql,
                rollup_source(&plan.source),
                limit,
            )
        })
        .await
        .map_err(|e| format!("preagg task panicked: {e}"))?
        .map_err(|e| e.to_string())?;
        Ok(rollup_execution_result(columns, rows, total_row_count))
    }
}

/// Automation's rollup reads: the whole rollup result as JSON
/// (`execute_preagg_sql`).
pub struct DuckDbRollupReads;

#[async_trait]
impl RollupReads for DuckDbRollupReads {
    async fn read_rollup(
        &self,
        preagg_sql: String,
        source: PreaggSource,
    ) -> Result<Value, RollupReadError> {
        spawn_blocking_with_hub(move || {
            agentic_connector::rollup::execute_preagg_sql(&preagg_sql, rollup_source(&source))
        })
        .await
        .map_err(|e| RollupReadError::Task(e.to_string()))?
        .map_err(|e| RollupReadError::Read(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MISSING: &str = "/does/not/exist/r6.parquet";

    fn missing() -> PreaggSource {
        PreaggSource::Local(MISSING.into())
    }

    /// A rollup that is gone reports, through either port, with the engine's
    /// message: the caller falls back to the warehouse rather than serving an
    /// empty answer.
    #[tokio::test]
    async fn both_adapters_report_a_missing_parquet() {
        let sql = format!("SELECT * FROM read_parquet('{MISSING}')");

        let typed = DuckDbRollupReader
            .read(
                RollupPlan {
                    sql: sql.clone(),
                    source: missing(),
                },
                10,
            )
            .await
            .expect_err("a missing rollup is an error");
        assert_eq!(
            typed,
            format!("runtime error: Parquet cache file not found: {MISSING}")
        );

        let json = DuckDbRollupReads
            .read_rollup(sql, missing())
            .await
            .expect_err("a missing rollup is an error");
        assert_eq!(
            json.to_string(),
            format!(
                "local Parquet execution failed: runtime error: Parquet cache file not found: {MISSING}"
            )
        );
    }

    /// Both arms map to the engine's: the blob arm keeps the endpoint the
    /// connection is prepared with, the local arm the file it checks.
    #[test]
    fn a_source_maps_arm_for_arm() {
        let local = missing();
        assert_eq!(
            rollup_source(&local),
            RollupSource::Local(std::path::Path::new(MISSING))
        );
        let blob = PreaggSource::Blob {
            uri: "s3://bucket/runtime/preagg/w/r.parquet".into(),
            config: oxy_airlayer_compat::query::BlobConfig {
                bucket: "bucket".into(),
                region: Some("us-west-2".into()),
                endpoint_url: Some("http://minio:9000".into()),
            },
        };
        assert_eq!(
            rollup_source(&blob),
            RollupSource::Blob {
                region: Some("us-west-2"),
                endpoint_url: Some("http://minio:9000"),
            }
        );
    }
}
