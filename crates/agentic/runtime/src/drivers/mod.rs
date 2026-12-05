//! The driver ports: how a surface starts, drives and reads agentic runs
//! without naming `agentic-pipeline` or a domain (depth agentic-4, B1).
//!
//! `agentic-pipeline` composes the domains and is headed for tier 3, used
//! only by `oxy-server`. A surface (an `oxy-api-*` crate, `agentic-http`) asks
//! for a run through one of these four traits instead, and `oxy-server` hands it
//! the one production implementation, `agentic_pipeline::drivers::PipelineDrivers`,
//! as [`AgenticDrivers`]:
//!
//! - [`AnalyticsRuns`]: start, resume, retry and queue analytics runs, run one
//!   headless, merge memory, and read the analytics run records;
//! - [`AutomationRuns`]: seed, drive, read and inline automation runs;
//! - [`AirwayRuns`]: start and submit airway runs, their leases, resets,
//!   backfill ranges and preview samples;
//! - [`ScheduleFire`]: fire a schedule now, or over a backfill window.
//!
//! **Wiring.** [`AgenticDrivers`] holds four `Arc`s, none of them optional. A
//! surface takes it as a required argument of its router or executor
//! constructor, so a router or executor that was never handed one does not
//! compile. It is never put in `AppState` (that would add a line under
//! `oxy-surface-core`) and never in an axum `Extension` (that resolves at run time).
//!
//! **The surface names no domain type.** Every request, result and error is
//! this crate's, the runtime's or the kernel's. Where a domain type was in the
//! old signature, this crate holds a mirror ([`crate::airway::reset`],
//! [`crate::airway::preview`], [`crate::airway::AirwayLease`],
//! [`AnalyticsRunRecord`]) or the type's text ([`crate::airway::AirwayRunError`]).
//! A typed analytics event crosses as its `(event_type, payload)` row, which
//! `agentic_core::events::Event::from_row` reads back ([`HeadlessRequest`]).
//!
//! **Errors come back unchanged**, so a transport still maps each to the status
//! and the terminal SSE event it does today.

mod airway;
mod analytics;
mod automation;
mod schedules;

use std::sync::Arc;

pub use airway::{AirwayRuns, CreateBackfillRange, StartAirway};
pub use analytics::{
    AnalyticsRunRecord, AnalyticsRuns, DriveArgs, EventRow, HeadlessMode, HeadlessRequest,
    InsertRun, RecordedRuntime, ResumeAnalytics, StartAnalytics, StartedRun, ThreadHistoryTurn,
};
pub use automation::{AutomationRuns, InlineAutomation, StartAutomation};
pub use schedules::ScheduleFire;

/// The provider that answers every question "accept", for a start that asks
/// for no human input ([`StartAnalytics::human_input`]). The core's own type,
/// named here so a transport does not import `agentic-core` (B5).
pub use agentic_core::human_input::AutoAcceptInputProvider;

/// The four driver ports, built once by `oxy-server` from
/// `agentic_pipeline::drivers::PipelineDrivers` and handed to every surface
/// that starts or reads a run. Cheap to clone: four `Arc`s.
#[derive(Clone)]
pub struct AgenticDrivers {
    pub analytics: Arc<dyn AnalyticsRuns>,
    pub automation: Arc<dyn AutomationRuns>,
    pub airway: Arc<dyn AirwayRuns>,
    pub schedules: Arc<dyn ScheduleFire>,
}
