//! Where a run's per-entity per-step detail goes (ruling R3): the summaries only
//! (`DetailRow`, quantiles across scenarios), never the raw per-scenario detail (R11).
//!
//! The executor holds an `Arc<dyn DetailSink>`. [`NoDetailSink`] says there is nowhere to
//! put it; the Airhouse sink (`detail_airhouse`, Task 12) writes it to the workspace's
//! Airhouse. Either way the run records what happened in `decision_runs.detail_status`, so a
//! run without detail says so rather than looking as if it had none to keep.

use async_trait::async_trait;
use oxy_decision::DetailRow;
use uuid::Uuid;

/// What became of a run's detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailStatus {
    /// Every row was written.
    Written { rows: usize },
    /// Not kept, and why ("no Airhouse", "detail sink not configured").
    Unavailable(String),
}

impl DetailStatus {
    /// The `decision_runs.detail_status` value.
    pub fn as_column(&self) -> String {
        match self {
            Self::Written { rows } => format!("written: {rows} rows"),
            Self::Unavailable(why) => format!("unavailable: {why}"),
        }
    }

    /// A `detail_status` column value without its row count (review M1): the count is
    /// `(1 + top k) × entities × steps × fields`, so it gives away how many candidates
    /// ranked top. `written: N rows` reads `written`; anything else is unchanged.
    pub fn uncounted(column: Option<String>) -> Option<String> {
        column.map(|c| match c.starts_with("written") {
            true => "written".to_string(),
            false => c,
        })
    }
}

/// Which detail rows to read back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DetailFilter {
    pub candidate: Option<u32>,
    pub entity: Option<String>,
    pub field: Option<String>,
    /// Only these entities (the caller's reach, [`super::reach::EntityScope`]); `None` is
    /// every entity. Never empty: a scope that allows none is answered without a read.
    pub within: Option<Vec<String>>,
    /// At most this many rows (the route caps it at 10 000 and flags truncation).
    pub limit: u32,
}

#[async_trait]
pub trait DetailSink: Send + Sync {
    async fn write(
        &self,
        workspace_id: Uuid,
        run_id: Uuid,
        rows: &[DetailRow],
    ) -> Result<DetailStatus, String>;

    async fn read(
        &self,
        workspace_id: Uuid,
        run_id: Uuid,
        filter: DetailFilter,
    ) -> Result<Vec<DetailRow>, String>;

    /// Remove `run_ids`' detail (decision retention, DE-12). Idempotent: a run with no rows
    /// left is not an error. A sink that cannot delete refuses, so retention keeps the runs
    /// unmarked rather than record a delete that never happened.
    async fn delete(&self, _workspace_id: Uuid, _run_ids: &[Uuid]) -> Result<(), String> {
        Err("this detail sink cannot delete".to_string())
    }
}

/// No sink on this node: every run's detail is unavailable, and says so.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoDetailSink;

pub const NO_SINK: &str = "detail sink not configured";

#[async_trait]
impl DetailSink for NoDetailSink {
    async fn write(&self, _: Uuid, _: Uuid, _: &[DetailRow]) -> Result<DetailStatus, String> {
        Ok(DetailStatus::Unavailable(NO_SINK.to_string()))
    }

    async fn read(&self, _: Uuid, _: Uuid, _: DetailFilter) -> Result<Vec<DetailRow>, String> {
        Err(NO_SINK.to_string())
    }
}

/// How long the run's close waits on the detail sink before recording a failure.
pub const DETAIL_WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// The `detail_status` of a run: what the sink did, or why it did nothing. A hung sink
/// costs a `failed: ... timed out` status, never the run.
pub async fn write_detail(
    sink: &dyn DetailSink,
    workspace_id: Uuid,
    run_id: Uuid,
    rows: Option<&Vec<DetailRow>>,
    limit: std::time::Duration,
) -> String {
    let Some(rows) = rows else {
        return DetailStatus::Unavailable("the run ended before its detail was summarized".into())
            .as_column();
    };
    match tokio::time::timeout(limit, sink.write(workspace_id, run_id, rows)).await {
        Ok(Ok(status)) => status.as_column(),
        Ok(Err(e)) => format!("failed: {e}"),
        Err(_) => format!("failed: writing detail timed out after {limit:?}"),
    }
}
