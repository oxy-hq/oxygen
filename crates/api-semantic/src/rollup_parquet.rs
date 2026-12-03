//! The pre-aggregation cycle's Parquet writer: `oxy-preagg`'s
//! [`RollupParquetWriter`] port over `agentic_connector::rollup`, the DuckDB
//! engine that writes a pulled rollup (out of `agentic_semantic::preagg` in
//! domain R6).
//!
//! `oxy-preagg` is a domain and may not name the connector crate, so the
//! adapter lives here, beside the other one this crate hands every cycle
//! ([`crate::preagg_blob_store`]), in the `PreaggWorkerConfig` that
//! [`crate::preagg_executor`] builds.

use std::path::Path;

use agentic_core::result::QueryResult;
use oxy_airlayer_compat::query::error::SemanticError;
use oxy_preagg::warehouse::RollupParquetWriter;

/// Stateless: each write opens its own bounded in-memory DuckDB.
pub struct DuckDbRollupParquet;

impl RollupParquetWriter for DuckDbRollupParquet {
    fn write(&self, result: &QueryResult, path: &Path) -> Result<bool, SemanticError> {
        // `message()`, not `to_string()`: the engine renders as
        // `SemanticError::Runtime` did, so re-wrapping its message keeps the
        // text the rebuild reports byte for byte.
        agentic_connector::rollup::write_result_to_parquet(result, path)
            .map_err(|e| SemanticError::Runtime(e.message().to_string()))
    }
}
