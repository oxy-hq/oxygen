//! The workspace's semantic side, as a run asks for it: the database configs
//! for dialect mapping, the engine cache, the rollup short-circuit's context
//! ([`SemanticWorkspace`]), and the metric-tree, anomaly and metric-usage ports
//! ([`MetricWorkspace`]).
//!
//! Out of `agentic-semantic` in domain R5, which re-exports every item at its
//! old path. The platform handle (`agentic_runtime::platform::PlatformContext`)
//! names these two traits as pieces, and a crate that may name only the
//! kernel and itself (`agentic-runtime`) cannot name `agentic-semantic`, a
//! sibling. Everything here is a type or a trait over this crate's own and
//! std's, so it moved down whole, unchanged.

pub mod metric_sink;
pub mod metric_workspace;
pub mod preagg_context;
pub mod refresh_key_cache;
pub mod rollup_manifests;
pub mod workspace;

pub use metric_sink::{AnalyticsMetricSink, SharedMetricSink};
pub use metric_workspace::MetricWorkspace;
pub use preagg_context::{BlobConfig, PreaggContext};
pub use refresh_key_cache::{RefreshKeyCache, RefreshKeyCacheEntry};
pub use rollup_manifests::RollupManifests;
pub use workspace::SemanticWorkspace;
