//! `query`'s rollup tier: a `semantic` query that a live pre-aggregation
//! covers is answered from the rollup's Parquet instead of the warehouse.
//!
//! The rule is the FSM's (`AnalyticsSolver::build_semantic_payload`):
//! [`try_resolve_preagg`] with the catalog's live rollups, so a manifest row
//! built from a since-edited definition is declined rather than served. Raw
//! `sql` and `verified` queries never reach here; nothing the model wrote is
//! matched against a rollup.
//!
//! A rollup read is not a warehouse query. It runs Oxy's own generated SQL
//! (`read_parquet` over a file the rebuild wrote) in an in-memory DuckDB, so
//! the customer's warehouse is not touched. That SQL still passes the
//! read-only gate before it runs; a refusal declines the rollup.

use agentic_core::connector::{ExecutionResult, SqlDialect};
use oxy_airlayer_compat::engine::query::QueryRequest;
use oxy_airlayer_compat::query::compile::{CompiledQuery, try_resolve_preagg};

use crate::SemanticCatalog;
// The tier's types live in `preagg_exec`, which the FSM shares; react names
// them here, where it always has.
pub use crate::preagg_exec::{RollupPlan, RollupReader, Rollups};
use crate::react::read_only::{gate, sqlparser_dialect};

/// The platform's rollups, as `query` uses them.
impl Rollups {
    /// The live rollup that answers `request` (compiled to `warehouse_sql`),
    /// if one covers it and its SQL passes the read-only gate.
    pub(super) fn plan(
        &self,
        catalog: &SemanticCatalog,
        request: &QueryRequest,
        warehouse_sql: &str,
    ) -> Option<RollupPlan> {
        let live = Some(catalog.live_rollups());
        let resolved = try_resolve_preagg(&self.context, request, warehouse_sql, "", live)?;
        let plan = into_plan(resolved)?;
        if let Err(r) = gate(&plan.sql, sqlparser_dialect(SqlDialect::DuckDb).as_ref()) {
            tracing::warn!(
                error = r.message(),
                "preagg: the read-only gate refused the rollup SQL; using the warehouse"
            );
            return None;
        }
        Some(plan)
    }

    /// The rollup's rows, or `None` when it will not read: the caller falls
    /// back to the warehouse, which has the same answer, slower.
    pub(super) async fn read(&self, plan: RollupPlan, limit: u64) -> Option<ExecutionResult> {
        let remote = plan.source.is_remote();
        match self.reader.read(plan, limit).await {
            Ok(exec) => Some(exec),
            Err(error) => {
                tracing::warn!(
                    remote,
                    %error,
                    "preagg rollup read failed; falling back to the warehouse"
                );
                None
            }
        }
    }
}

/// The rollup half of a resolved query; `None` for the warehouse.
fn into_plan(compiled: CompiledQuery) -> Option<RollupPlan> {
    match compiled {
        CompiledQuery::Preaggregation {
            preagg_sql, source, ..
        } => Some(RollupPlan {
            sql: preagg_sql,
            source,
        }),
        CompiledQuery::Warehouse { .. } => None,
    }
}
