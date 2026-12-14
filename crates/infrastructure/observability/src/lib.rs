//! Observability crate for Oxy.
//!
//! Provides the `ObservabilityStore` trait with its sole backend (ClickHouse),
//! a tracing `SpanCollectorLayer`, and the `init_observability` bridge that
//! wires them together.

pub mod backends;
/// The burn-rate rules are kernel vocabulary (`oxy_shared::burn_rate`), kept at
/// their old path.
pub use oxy_shared::burn_rate;
pub mod custom_app_sink;
pub mod duration;
pub mod execution_analytics;
pub mod fleet_health;
pub(crate) mod flush_queue;
pub mod global;
pub mod heartbeat;
pub mod layer;
pub mod metric_usage;
pub mod replay_types;
pub mod scope;
pub mod session_insights;
pub mod store;
pub mod telemetry;
pub mod types;

pub use burn_rate::{
    ALERT_WINDOWS_MINUTES, BurnVerdict, Severity, SloConfig, evaluate as evaluate_burn_rate,
};
pub use custom_app_sink::{
    record_client_errors as record_custom_app_client_errors,
    record_event as record_custom_app_event, record_logs as record_custom_app_logs,
    record_replay_chunks as record_custom_app_replay_chunks, spawn_custom_app_bridges,
};
pub use duration::{DURATIONS, DurationWindow, RETENTION_DAYS};
pub use global::{ObservabilityHandle, get_global, set_global};
pub use layer::{SpanCollectorLayer, current_trace_id};
pub use scope::{WORKSPACE_ATTRIBUTE, WorkspaceScope};
pub use session_insights::{AppKey, InsightNoteQuery, SessionInsightsStore};
pub use store::ObservabilityStore;
pub use telemetry::{
    build_layer_and_receiver, build_observability_layer, init_observability, init_stdout,
    observability_filter, shutdown, spawn_bridge,
};
pub use types::*;
