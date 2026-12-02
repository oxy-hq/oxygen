//! A schedule backfill's request and result. Out of
//! `agentic_pipeline::scheduler` (depth agentic-4, B1), which re-exports both
//! at their old paths.

use serde::Deserialize;

/// Inputs for `agentic_pipeline::scheduler::backfill_schedule`. Body of the backfill HTTP endpoint.
#[derive(Debug, Clone, Deserialize)]
pub struct BackfillRequest {
    /// Inclusive lower bound of the range to backfill (UTC).
    pub from: chrono::DateTime<chrono::Utc>,
    /// Inclusive upper bound; must be strictly greater than `from`.
    pub to: chrono::DateTime<chrono::Utc>,
    /// Execution-side throttle hint: `"sequential"` | `"<N>"` | `"all"`.
    /// Currently advisory — recorded on each run's metadata for a future
    /// executor that honors per-schedule throttling. Seeding itself is
    /// sequential.
    #[serde(default)]
    pub concurrency: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BackfillResult {
    /// The runs that were successfully seeded into the queue.
    pub run_ids: Vec<String>,
    /// Total cron occurrences enumerated in the requested window. May
    /// exceed `run_ids.len()` if some seed calls failed.
    pub planned: usize,
}
