//! A chunked airway backfill's vocabulary: its chunking, its coverage report,
//! its range row and the queued task that drives one.
//!
//! Out of `agentic_pipeline::{backfill, backfill_task}` (depth agentic-4, B1),
//! which re-exports each item at its old path. What reads and writes the
//! airway domain's range and checkpoint tables stays there, behind
//! `crate::drivers::AirwayRuns`. The enqueue writes only the runtime's run and
//! queue rows, so it is here.

use agentic_core::delegation::TaskSpec;
use agentic_core::run_queue::{NewRootRun, RunQueue};
use sea_orm::DatabaseTransaction;

use chrono::{DateTime, Datelike, Duration, FixedOffset, Months, TimeZone, Utc};
use sea_orm::{DatabaseConnection, DbErr, TransactionTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Granularity of a backfill chunk. Pick the coarsest that keeps a single chunk
/// a tractable unit of work + a useful resume/coverage granularity — month is a
/// good default (it also aligns with `year(business_date)`-style partitioning).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkGranularity {
    Day,
    Week,
    Month,
}

impl ChunkGranularity {
    /// Parse from a CLI/config string. `None` for unknown.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "day" | "daily" => Some(Self::Day),
            "week" | "weekly" => Some(Self::Week),
            "month" | "monthly" => Some(Self::Month),
            _ => None,
        }
    }

    /// Canonical lowercase name, for persisting on a `backfill_ranges` row.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }

    /// Start of the period containing `t`, in UTC: month → 1st 00:00, week →
    /// Monday 00:00, day → 00:00.
    fn period_start(self, t: DateTime<Utc>) -> DateTime<Utc> {
        let d = t.date_naive();
        let aligned = match self {
            Self::Day => d,
            Self::Week => d - Duration::days(i64::from(d.weekday().num_days_from_monday())),
            Self::Month => d.with_day(1).expect("day 1 is always valid"),
        };
        Utc.from_utc_datetime(&aligned.and_hms_opt(0, 0, 0).expect("midnight is valid"))
    }

    /// The next period boundary at/after the period start of `t`.
    fn next_boundary(self, t: DateTime<Utc>) -> DateTime<Utc> {
        let ps = self.period_start(t);
        match self {
            Self::Day => ps + Duration::days(1),
            Self::Week => ps + Duration::weeks(1),
            Self::Month => ps + Months::new(1),
        }
    }
}

/// One half-open `[start, end)` backfill window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

/// Split `[start, end)` into period-aligned half-open chunks. The first chunk
/// starts at `start` (not its period boundary) and the last ends at `end`, so
/// the chunks' union is exactly `[start, end)` with no gaps or overlaps. Empty
/// when `start >= end`. The interior boundaries are aligned (e.g. the 1st of each
/// month), which makes resume/coverage line up with calendar periods.
pub fn enumerate_chunks(
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    granularity: ChunkGranularity,
) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let chunk_end = granularity.next_boundary(cursor).min(end);
        chunks.push(Chunk {
            start: cursor,
            end: chunk_end,
        });
        cursor = chunk_end;
    }
    chunks
}

/// One chunk's coverage row (serialized for the HTTP coverage endpoint and the
/// CLI `--json` output).
#[derive(Debug, Clone, Serialize)]
pub struct CoverageChunk {
    pub period_start: DateTime<FixedOffset>,
    pub period_end: DateTime<FixedOffset>,
    pub status: String,
    pub run_id: Option<String>,
    pub row_count: Option<i64>,
    pub attempts: i32,
    pub error: Option<String>,
}

/// Rollup of coverage: how many chunks are `done`, the loaded *envelope*
/// (min/max over `done` chunks — NOT necessarily gap-free), and how many chunks
/// are still missing.
#[derive(Debug, Clone, Serialize)]
pub struct CoverageSummary {
    pub total: usize,
    pub done: usize,
    /// Earliest `period_start` / latest `period_end` across `done` chunks, or
    /// `null` when nothing is done yet. This is an envelope: an interior
    /// not-`done` chunk does not narrow it — check `missing` / per-chunk status.
    pub loaded_from: Option<DateTime<FixedOffset>>,
    pub loaded_to: Option<DateTime<FixedOffset>>,
    pub missing: usize,
}

/// Full coverage report — every checkpoint chunk plus the rollup. Scoped either
/// to a single range (`range_id = Some`, the drill-in view) or to a whole
/// pipeline across all its ranges (`range_id = None`, the CLI/overall view).
#[derive(Debug, Clone, Serialize)]
pub struct CoverageReport {
    pub pipeline_ref: String,
    /// The range this report covers, or `None` for a pipeline-wide aggregate.
    pub range_id: Option<Uuid>,
    pub chunks: Vec<CoverageChunk>,
    pub summary: CoverageSummary,
}

/// One backfill range plus its chunk tally, for the ranges list / gantt.
#[derive(Debug, Clone, Serialize)]
pub struct BackfillRangeInfo {
    pub id: Uuid,
    pub pipeline_ref: String,
    pub requested_from: DateTime<FixedOffset>,
    pub requested_to: DateTime<FixedOffset>,
    pub granularity: String,
    pub concurrency: i32,
    pub created_by: Option<Uuid>,
    pub status: String,
    pub created_at: DateTime<FixedOffset>,
    pub updated_at: DateTime<FixedOffset>,
    /// Chunk tally for this range.
    pub total: usize,
    pub done: usize,
    pub missing: usize,
}

/// The `kind` of the task, and the `source_type` of its run.
pub const AIRWAY_BACKFILL_RANGE_KIND: &str = "airway_backfill_range";

/// What the run is called in the run lists.
const RUN_NAME: &str = "Airway chunked backfill";

/// One queued drive of a backfill range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackfillRangeTask {
    pub range_id: Uuid,
    /// `false`: drive the range's whole window (a new range). `true`: re-run
    /// only its not-`done` chunks (Resume).
    pub resume: bool,
}

/// Record a run for `task` in `workspace_id` and queue it for the worker fleet,
/// in one transaction, through `queue`. Returns the run id.
pub async fn enqueue_backfill_range(
    db: &DatabaseConnection,
    queue: &dyn RunQueue<DatabaseTransaction>,
    workspace_id: Uuid,
    task: BackfillRangeTask,
) -> Result<String, DbErr> {
    let run_id = Uuid::new_v4().to_string();
    let spec = TaskSpec::Custom {
        kind: AIRWAY_BACKFILL_RANGE_KIND.to_string(),
        payload: serde_json::to_value(task).map_err(|e| DbErr::Custom(e.to_string()))?,
    };
    let metadata = serde_json::json!({
        "trigger": if task.resume { "resume" } else { "backfill" },
        "range_id": task.range_id,
    });
    // The run row and its root task, through the kernel's `RunQueue` port
    // (domain R5): the same two writes in one transaction, by the one writer
    // of that pair.
    let txn = db.begin().await?;
    queue
        .submit_root(
            &txn,
            NewRootRun {
                run_id: run_id.clone(),
                workspace_id,
                name: RUN_NAME.to_string(),
                source_type: AIRWAY_BACKFILL_RANGE_KIND.to_string(),
                metadata: Some(metadata),
                spec,
                policy: None,
            },
        )
        .await
        .map_err(|e| match e.source.downcast::<DbErr>() {
            Ok(db_err) => *db_err,
            Err(other) => DbErr::Custom(other.to_string()),
        })?;
    txn.commit().await?;
    Ok(run_id)
}
