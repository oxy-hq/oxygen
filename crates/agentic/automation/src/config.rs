//! The automation document the runner loads and persists.
//!
//! [`AutomationConfig`], the lenient reading of an `.automation.yml`, is kernel
//! vocabulary, `oxy_config::model::AutomationConfig`, since the domain backlog
//! moved it there; re-exported here at its old path.

pub use oxy_config::model::AutomationConfig;

// ── Semantic query config (re-exported from agentic-semantic) ──────────────
//
// These types now live in `oxy_airlayer_compat::query::config` so the analytics
// domain can construct them without taking a dep on `agentic-automation`.
// Re-exported here to keep existing call sites working.

pub use oxy_airlayer_compat::query::config::{
    ArrayFilter, DateRangeFilter, ScalarFilter, SemanticFilter, SemanticFilterType, SemanticOrder,
    SemanticQueryConfig, TimeDimensionConfig, TimeGranularity,
};
