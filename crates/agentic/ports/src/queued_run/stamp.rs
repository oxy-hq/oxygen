//! [`ExecutionStamp`]: the driven port a queued analytics attempt takes its
//! run with, and [`RunExecution`], what it reads back.
//!
//! The stamp is two columns on the analytics domain's own extension table
//! (`execution_started_at`, `execution_heartbeat_at`; see
//! `agentic_analytics::extension::execution`), so the statements stay there.
//! This crate names no domain, so the sequence that uses them ([`super::attempt`],
//! [`super::admission`], [`super::heartbeat`]) takes the stamp as this port.
//! `agentic-pipeline`'s `AnalyticsExecutionStamp` is the one implementation,
//! over the analytics functions; it is required wherever the sequence runs
//! (depth agentic-4, B0).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::{DatabaseConnection, DbErr};

/// What a run's extension row records about its execution. The analytics
/// domain's `RunExecution`, mirrored field for field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunExecution {
    /// When an attempt began executing the run. `None`: no attempt has.
    pub started_at: Option<DateTime<Utc>>,
    /// The executing attempt's newest proof of life.
    pub heartbeat_at: Option<DateTime<Utc>>,
}

impl RunExecution {
    /// When the executing attempt was last known alive: its newest beat, or
    /// the stamp itself for a row that has one and no beat. `None` when no
    /// attempt has begun the run.
    pub fn last_alive(&self) -> Option<DateTime<Utc>> {
        self.heartbeat_at.or(self.started_at)
    }
}

/// The execution stamp of an analytics run, as a port.
///
/// Every method is the analytics function of the same name, unchanged: see
/// `agentic_analytics::extension::{begin_execution, beat_execution,
/// get_run_execution}` for the statements and their guarantees.
#[async_trait]
pub trait ExecutionStamp: Send + Sync {
    /// Take the run for this attempt: `Ok(true)` when this attempt now owns
    /// it, `Ok(false)` when it is not this attempt's to run.
    async fn begin(&self, db: &DatabaseConnection, run_id: &str) -> Result<bool, DbErr>;

    /// Re-stamp the executing attempt's heartbeat: `Ok(false)` once the run
    /// has ended.
    async fn beat(&self, db: &DatabaseConnection, run_id: &str) -> Result<bool, DbErr>;

    /// What the run's extension row records about its execution; `None` when
    /// the run has no extension row.
    async fn get(
        &self,
        db: &DatabaseConnection,
        run_id: &str,
    ) -> Result<Option<RunExecution>, DbErr>;
}
