//! Shared semantic-query compile helpers, preagg-aware.
//!
//! First extracted out of `agentic-automation` (as the `agentic-semantic`
//! crate) so both the analytics domain and the automation domain can call the
//! same preagg-aware compile path without violating the domain-to-domain
//! dependency ban. Folded into this crate in V3-b (2026-12-03): every type it
//! speaks is airlayer's, so as its own kernel crate it was one more
//! kernel -> kernel edge (`agentic-semantic -> oxy-airlayer-compat`).
//!
//! It decides which rollup answers a query and writes the SQL that reads it
//! (`CompiledQuery::Preaggregation`); it runs nothing. The DuckDB reads and
//! the rollup Parquet write are `agentic_connector::rollup` (domain R6), whose
//! integration tests also hold the rollup-vs-warehouse equivalence test that
//! used to live here. The manifest read and the local-file probe sit behind
//! [`RollupManifests`] (R6 part 2), so it does no file IO.
//!
//! Its error is [`SemanticError`] at this module's path, distinct from the
//! crate root's YAML parse error of the same name.

pub mod compile;
pub mod config;
mod engine_compile;
pub mod error;
pub mod instance_scope;
pub mod rollup_freshness;
pub mod rollup_manifests;
/// A copy of `oxy_config::duckdb_s3::escape_string` (domain R6 part 2).
pub mod sql_escape;
/// The workspace's semantic contract (`metric_sink`, `metric_workspace`,
/// `refresh_key_cache`, `workspace`): [`crate::workspace_semantic`]'s since
/// domain R5, named here at the paths the compile's callers already use.
pub use crate::workspace_semantic::{metric_sink, metric_workspace, refresh_key_cache, workspace};

pub use compile::{
    BlobConfig, CompiledQuery, PreaggContext, PreaggSource, compile_with_engine,
    get_database_from_views, resolve_and_compile, resolve_and_compile_cached,
};
pub use error::SemanticError;
pub use metric_sink::{AnalyticsMetricSink, SharedMetricSink};
pub use metric_workspace::MetricWorkspace;
pub use rollup_manifests::RollupManifests;
pub use workspace::SemanticWorkspace;
