//! An airway run's vocabulary, as callers name it: its start error, its
//! history row, its lease row and its retry delay.
//!
//! Out of `agentic_pipeline::{airway_run, executor}` (depth agentic-4, B1),
//! which re-exports each item at its old path. [`AirwayRunError::Airway`] carries
//! the airway domain error's text, not the error, so this crate names no
//! domain: every caller only ever formatted it, and its `Display` is unchanged.

pub mod backfill;
pub mod change_check;
pub mod preview;
/// The kernel's since domain R5 (`agentic_core::airway_reset`).
pub use agentic_core::airway_reset as reset;

use chrono::{DateTime, Utc};
use sea_orm::DbErr;
use thiserror::Error;

/// How long a task whose pipeline YAML could not be resolved on this node
/// waits before being handed to a worker again.
///
/// Equal to `AIRWAY_LEASE_RETRY_SECS`, which is the cadence that goes with
/// the ceiling (`AIRWAY_UNAVAILABLE_MAX_WAIT_SECS`, beside it in
/// `agentic_pipeline::executor`) — the two deferral kinds share `first_deferred_at`, so
/// they share a budget, and a budget is a count of retries as much as a span of
/// time. This was `5`, chosen against a 300s ceiling where it meant ~60
/// claim→defer cycles. Against 43200s the same `5` means **~8,640** cycles,
/// each a queue claim, a `defer_task` UPDATE and a log line; N tasks stuck in
/// one compile window would churn at N/5 claims per second for its duration.
/// At 30s the count matches the lease deferral's ~1,440, which is the churn
/// this queue is already designed for.
///
/// The cost is recovery latency: a blip now clears in up to 30s rather than 5.
/// That is the right way round for a condition measured in promote times, and
/// nothing user-facing waits on it — the submit path is bounded far sooner by
/// `ADMISSION_MAX_ATTEMPTS`.
///
/// Escalating (short delays first, then long) would beat both, and needs a
/// defer count the executor cannot see: `TaskAssignment` carries none, so it
/// would mean a change in `agentic-runtime`.
pub const AIRWAY_UNAVAILABLE_RETRY_SECS: u64 = 30;

/// Whether a run's stored `source_type` is an airway run's. The transport asks
/// here rather than comparing against the kernel's `AIRWAY_SOURCE_TYPE`, which
/// it may not name (rule `transport-enters-through-the-facade`).
pub fn is_airway_source_type(source_type: &str) -> bool {
    source_type == agentic_core::task_kind::AIRWAY_SOURCE_TYPE
}

/// One row in the run-history list for a pipeline.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AirwayRunSummary {
    pub run_id: String,
    pub status: String,
    pub created_at: chrono::DateTime<chrono::FixedOffset>,
    pub updated_at: chrono::DateTime<chrono::FixedOffset>,
    /// Backfill window `[from, to)` (RFC3339) if this run was a backfill; `None`
    /// for a normal/incremental run. Lets the UI show which period a run covers
    /// instead of only its wall-clock timestamp.
    pub backfill_from: Option<String>,
    pub backfill_to: Option<String>,
}

#[derive(Debug, Error)]
pub enum AirwayRunError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("airway: {0}")]
    /// The airway domain error (`agentic_airway::AirwayError`), as its text:
    /// every caller formats it, none inspects it.
    Airway(String),
    #[error("database error: {0}")]
    Db(#[from] DbErr),
    #[error("io error reading airway spec: {0}")]
    Io(String),
    /// The pipeline's YAML could not be resolved **on this node** — the
    /// compile boundary could not be asked, or the revision has nothing
    /// compiled and this process holds no working copy.
    ///
    /// Distinct from [`InvalidInput`](Self::InvalidInput) because the caller
    /// did nothing wrong and retrying is the correct response: mid-deploy and
    /// not-yet-compiled are transient states, not bad requests. Callers should
    /// answer 503, not 400 (`agentic-http`'s airway route does).
    #[error("airway spec unavailable on this node: {0}")]
    Unavailable(String),
    /// The promoted revision does not serve this ref, and this node holds no
    /// working copy that could (`PipelineRefError::NotInRevision`).
    ///
    /// Retryable like [`Unavailable`](Self::Unavailable) — a compile promoting
    /// the ref is the normal resolution — and kept apart from it because the
    /// two want different things from a caller: `Unavailable` wants patience,
    /// this wants a compile. Folded into one variant, a transport could not say
    /// which, and an interactive submit could not ask for the compile that
    /// would make its retry succeed (`airway_request::submit_airway_run`).
    ///
    /// Same display prefix as `Unavailable` on purpose: every caller that only
    /// prints the error keeps the text it had while this was one variant.
    #[error("airway spec unavailable on this node: {0}")]
    NotInRevision(String),
    /// A run this caller wanted to (re)drive is already in flight.
    ///
    /// No longer raised by `start_airway_run`: submit coalesces onto a queued
    /// run and the executor defers at claim, so contention never surfaces as
    /// an error. The remaining producer is the backfill re-drive path, where
    /// a chunk's PRIOR run is still queued or claimed by a worker.
    ///
    /// Carries the incumbent's `run_id` so callers can link to it instead of
    /// reporting a bare "busy" — the UI shows what is already running, and a
    /// scheduler can record *which* run it collapsed into.
    #[error("pipeline `{pipeline_name}` already has a run in flight ({run_id})")]
    AlreadyRunning {
        pipeline_name: String,
        run_id: String,
    },
}

/// One pipeline's single-flight lease, as `agentic_airway`'s
/// `extension::pipeline_lease::Model` records it, field for field. The port
/// returns this row rather than the domain's entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AirwayLease {
    pub workspace_id: uuid::Uuid,
    pub pipeline_name: String,
    /// Run currently holding the lease.
    pub run_id: String,
    pub acquired_at: DateTime<Utc>,
    /// Crash backstop: a lease past this no longer blocks anything.
    pub expires_at: DateTime<Utc>,
}
