//! Shared semantic-query compile helpers, preagg-aware.
//!
//! Extracted out of `agentic-automation` so both the analytics domain and
//! the automation domain can call the same preagg-aware compile path
//! without violating the domain-to-domain dependency ban.
//!
//! It decides which rollup answers a query and writes the SQL that reads it
//! (`CompiledQuery::Preaggregation`); it runs nothing. The DuckDB reads and
//! the rollup Parquet write moved to `agentic_connector::rollup` in domain R6,
//! so this crate names no engine and no agentic crate.

pub mod compile;
pub mod config;
mod engine_compile;
pub mod error;
/// [`metric_sink::AnalyticsMetricSink`], the port a run records its metric
/// usage through (depth E6, from `agentic-analytics`).
pub mod metric_sink;
/// [`metric_workspace::MetricWorkspace`], the metric piece of the facade's
/// `ProjectContext` (depth E6).
pub mod metric_workspace;
#[cfg(test)]
mod preagg_equivalence_tests;
pub mod refresh_key_cache;
pub mod workspace;

pub use compile::{
    BlobConfig, CompiledQuery, PreaggContext, PreaggSource, compile_with_engine,
    get_database_from_views, resolve_and_compile, resolve_and_compile_cached,
};
pub use error::SemanticError;
pub use metric_sink::{AnalyticsMetricSink, SharedMetricSink};
pub use metric_workspace::MetricWorkspace;
pub use workspace::SemanticWorkspace;
