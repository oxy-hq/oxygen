//! Why a retry started nothing. Out of `agentic_pipeline::retry` (depth
//! agentic-4, B1), which re-exports it at its old path.

use sea_orm::DbErr;

#[derive(Debug)]
pub enum RetryError {
    /// The originating run id doesn't resolve.
    NotFound,
    /// The original run isn't in a state we can retry from, or its source
    /// type lacks a reconstruction path.
    NotRetryable(String),
    /// Reconstructing succeeded but seeding the new run failed.
    SeedFailed(String),
    /// A single-flight refusal: the pipeline already has a run in flight, or
    /// this run's task is still queued/claimed by a worker. Caller state, NOT a
    /// server fault — mapped to 409, matching the contract the HTTP start path
    /// already follows. Routing these through `SeedFailed` made a refused retry
    /// present as a 500, and the cross-replica-cancel path makes that the
    /// COMMON outcome, so it would page.
    Conflict(String),
    /// This node could not resolve the airway pipeline the retry re-seeds —
    /// the compile boundary could not be asked, or the promoted revision does
    /// not serve the ref and this node has no working copy. Retryable: the
    /// caller answers it as `POST /agentic-airway/runs` does (`503`), not as a
    /// server fault.
    AirwayNotServable(crate::airway::AirwayRunError),
    Db(DbErr),
}

impl std::fmt::Display for RetryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RetryError::NotFound => write!(f, "run not found"),
            RetryError::NotRetryable(m) => write!(f, "{m}"),
            RetryError::SeedFailed(m) => write!(f, "seed failed: {m}"),
            // No "failed:" prefix — this is a refusal, not a failure.
            RetryError::Conflict(m) => write!(f, "{m}"),
            RetryError::AirwayNotServable(e) => write!(f, "{e}"),
            RetryError::Db(e) => write!(f, "db error: {e}"),
        }
    }
}

impl From<DbErr> for RetryError {
    fn from(e: DbErr) -> Self {
        RetryError::Db(e)
    }
}
