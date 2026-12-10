//! Domain-specific events for the analytics pipeline.
//!
//! The vocabulary lives in the kernel (`agentic_core::analytics_events`) so a
//! reader of the event log need not name this crate; it is re-exported here at
//! its old path.

pub use agentic_core::analytics_events::{AnalyticsEvent, QuerySource};
