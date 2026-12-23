//! A recording monitor's forecast history, backfilled into Airdynamic (Call 66).
//!
//! Live recording gives a world only the steps a scan forecasts from today (R8) and no
//! history. A backfill refits the monitor at past origins instead: for each origin it runs
//! the scan's own [`scan_one`] with `now = origin` and `steps_ahead = ahead`, and builds the
//! origin's commands with [`backfill_commands`]: forward rows only, issued at the first step
//! past the origin's last trusted bucket, so a forecast `h` steps out lands at Airdynamic
//! horizon `h − 1`. Those rows are issued long before they are recorded, so the writer's
//! as-of rule makes them `backfill = true`.
//!
//! - [`BackfillRequest`] is the route's body, its caps checked by [`BackfillRequest::check`];
//!   [`origins`] the instants it refits at, oldest first.
//! - [`select`] names the one recording monitor a request backfills.
//! - [`enqueue_backfill`] queues the whole backfill as one `metric_monitor_backfill` task
//!   ([`BackfillPayload`]), under [`backfill_policy`].
//! - [`commands_for`] is the task's computation and [`submit_all`] its writes: each command
//!   through the same keyed submit the live scan uses, one transaction per command. Rows
//!   reach Airhouse only through `airdynamic_record` (one writer).
//! - [`BackfillSummary`] is what the run answers: segments, how many recorded, the skipped
//!   (segment, origin) pairs by reason, commands and rows. A backfill that builds no command
//!   fails, for good ([`BackfillError::RecordedNothing`]).
//!
//! The payload freezes the monitor and `now`, so a retried task refits the same origins of the
//! same monitor, and a command already recorded is recorded again with nothing new (a
//! prediction is keyed on its producer, issue time and step).

use std::sync::Arc;

use agentic_core::delegation::{BackoffStrategy, RetryPolicy, TaskPolicy, TaskSpec};
use agentic_core::run_queue::{NewRootRun, RunQueue, RunQueueError};
use agentic_core::task_executor::no_custom_executor;
use agentic_core::task_queue::{DedupeKey, Enqueued};
use chrono::{DateTime, Duration, Utc};
use oxy_airdynamic_wire::command::RecordCommand;
use oxy_airlayer_compat::MetricTreeRunner;
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};
use serde::{Deserialize, Serialize};
use tracing::Instrument;
use uuid::Uuid;

use crate::airdynamic_record::{backfill_commands, log_forward_fit_failures, step_of, submit};
use crate::config::{MonitorConfig, MonitorEntry};
use crate::service::{MonitorOutcome, ScanError, scan_one};

#[cfg(test)]
mod tests;

/// The backfill's `TaskSpec::Custom` kind, and its run's `source_type`: a stored contract,
/// spelled once in the kernel so the pipeline's root-retry opt-in can name it.
pub const METRIC_MONITOR_BACKFILL_SOURCE_TYPE: &str =
    agentic_core::task_kind::METRIC_MONITOR_BACKFILL_SOURCE_TYPE;

/// What a backfill's failure text starts with when another attempt may succeed (the
/// semantic model or the warehouse briefly unreadable, the queue's database briefly down).
pub const RETRYABLE: &str = "metric_monitor_backfill:retryable";

/// At most a year of weekly origins.
pub const MAX_ORIGINS: u32 = 52;
/// Origins at most four weeks apart.
pub const MAX_EVERY_DAYS: u32 = 28;
/// At most four weeks of daily steps per origin.
pub const MAX_AHEAD: u32 = 28;

/// What the run is called in the Orchestrator Dashboard.
const RUN_NAME: &str = "Monitor forecast backfill";

fn default_origins() -> u32 {
    26
}
fn default_every_days() -> u32 {
    7
}
fn default_ahead() -> u32 {
    14
}

/// `POST …/semantic/anomalies/backfill-forecasts`'s body: refit `monitor` at `origins`
/// past origins `every_days` apart and record `ahead` steps from each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackfillRequest {
    /// The monitor's `label`, or its `measure` when no monitor carries that label.
    pub monitor: String,
    #[serde(default = "default_origins")]
    pub origins: u32,
    #[serde(default = "default_every_days")]
    pub every_days: u32,
    #[serde(default = "default_ahead")]
    pub ahead: u32,
}

impl BackfillRequest {
    /// The request with the defaults: 26 weekly origins, 14 steps ahead.
    pub fn new(monitor: impl Into<String>) -> Self {
        Self {
            monitor: monitor.into(),
            origins: default_origins(),
            every_days: default_every_days(),
            ahead: default_ahead(),
        }
    }

    /// The caps: `origins` in `1..=52`, `every_days` in `1..=28`, `ahead` in `1..=28`.
    pub fn check(&self) -> Result<(), BackfillError> {
        if !(1..=MAX_ORIGINS).contains(&self.origins) {
            return Err(BackfillError::Origins(self.origins));
        }
        if !(1..=MAX_EVERY_DAYS).contains(&self.every_days) {
            return Err(BackfillError::EveryDays(self.every_days));
        }
        if !(1..=MAX_AHEAD).contains(&self.ahead) {
            return Err(BackfillError::Ahead(self.ahead));
        }
        Ok(())
    }
}

/// Why a backfill was refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum BackfillError {
    #[error("`origins` must be 1 to {MAX_ORIGINS}, not {0}")]
    Origins(u32),
    #[error("`every_days` must be 1 to {MAX_EVERY_DAYS}, not {0}")]
    EveryDays(u32),
    #[error("`ahead` must be 1 to {MAX_AHEAD}, not {0}")]
    Ahead(u32),
    #[error("`.monitor.yml` has no monitor labelled or measuring {0:?}")]
    NoSuchMonitor(String),
    #[error("{1} monitors in `.monitor.yml` answer to {0:?}; give one a unique `label`")]
    Ambiguous(String, usize),
    #[error("monitor {0:?} does not record forecasts; set `record_forecasts: true` on it")]
    NotRecording(String),
    #[error("monitor {0:?} names no entity (no `filters`, no `group_by`), so nothing routes")]
    NoEntity(String),
    #[error(
        "monitor {0:?} has a grain Airdynamic cannot take (a month, or a week not starting Monday)"
    )]
    Grain(String),
    #[error("{0}")]
    Scan(#[from] ScanError),
    #[error("queueing a record command: {0}")]
    Queue(#[from] DbErr),
    #[error("a segment's scan panicked: {0}")]
    Panicked(String),
    #[error(
        "the monitor scan failed for every one of its {pairs} (segment, origin) pairs; the last: {last}"
    )]
    EveryScanFailed { pairs: usize, last: String },
    #[error("the backfill recorded nothing: {0}")]
    RecordedNothing(BackfillSummary),
}

impl BackfillError {
    /// Whether another attempt may succeed: a semantic or warehouse read, or the queue's
    /// database. A monitor's config or its fit fails the same way again.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            BackfillError::Scan(ScanError::FetchSeries(_)) | BackfillError::Queue(_)
        )
    }
}

/// The instants a backfill refits at: `now − every_days × i` for `i = 1..=origins`, oldest
/// first.
pub fn origins(now: DateTime<Utc>, req: &BackfillRequest) -> Vec<DateTime<Utc>> {
    (1..=i64::from(req.origins))
        .rev()
        .map(|i| now - Duration::days(i64::from(req.every_days) * i))
        .collect()
}

/// The one monitor `name` picks: the monitor labelled `name`, or, when none is, the one
/// whose `measure` is `name`. It must record forecasts, at a grain Airdynamic takes.
pub fn select<'a>(
    config: &'a MonitorConfig,
    name: &str,
) -> Result<&'a MonitorEntry, BackfillError> {
    let labelled: Vec<&MonitorEntry> = (config.monitors.iter())
        .filter(|m| m.label.as_deref() == Some(name))
        .collect();
    let matched = match labelled.is_empty() {
        true => (config.monitors.iter())
            .filter(|m| m.measure == name)
            .collect(),
        false => labelled,
    };
    let entry = match matched.as_slice() {
        [] => return Err(BackfillError::NoSuchMonitor(name.to_string())),
        [one] => *one,
        many => return Err(BackfillError::Ambiguous(name.to_string(), many.len())),
    };
    if !entry.records_forecasts() {
        return Err(BackfillError::NotRecording(name.to_string()));
    }
    if step_of(entry).is_none() {
        return Err(BackfillError::Grain(name.to_string()));
    }
    if entry.filters.is_empty() && entry.group_by.is_none() {
        return Err(BackfillError::NoEntity(name.to_string()));
    }
    Ok(entry)
}

/// One backfill task: `monitor` as the route read it (file defaults applied, not fanned
/// out), and the `now` its origins count back from.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackfillPayload {
    pub workspace_id: Uuid,
    pub request: BackfillRequest,
    pub monitor: MonitorEntry,
    pub now: DateTime<Utc>,
}

/// Six retries, 30 s doubling to 600 s, of a failure marked [`RETRYABLE`] or an old
/// worker's refusal of the kind (`no_custom_executor`, during a rolling deploy or after a
/// rollback), and of nothing else: a monitor's config or fit fails the same way again.
pub fn backfill_policy() -> TaskPolicy {
    TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries: 6,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: 30_000,
                max_delay_ms: 600_000,
            },
            retry_on: vec![
                RETRYABLE.to_string(),
                no_custom_executor(METRIC_MONITOR_BACKFILL_SOURCE_TYPE),
            ],
        }),
        fallback_targets: Vec::new(),
    }
}

/// Queue `p` as a root run through the caller's transaction `txn`, keyed on the workspace,
/// the monitor and the request: while one such backfill is live, another joins it and the
/// queue removes this call's run row through `txn`. Neither begins nor commits. The task id
/// is the run id: this call's when queued, the live one's when joined.
pub async fn enqueue_backfill(
    txn: &DatabaseTransaction,
    queue: &dyn RunQueue<DatabaseTransaction>,
    p: &BackfillPayload,
) -> Result<String, RunQueueError> {
    let run_id = Uuid::now_v7().to_string();
    let payload = serde_json::to_value(p).map_err(|e| RunQueueError {
        run_id: run_id.clone(),
        source: Box::new(e),
    })?;
    let spec = TaskSpec::Custom {
        kind: METRIC_MONITOR_BACKFILL_SOURCE_TYPE.to_string(),
        payload,
    };
    let r = &p.request;
    let shape = format!("{}/{}/{}", r.origins, r.every_days, r.ahead);
    let ws = p.workspace_id.to_string();
    let key = DedupeKey::for_spec(&spec, &[&ws, &r.monitor, &shape]);
    let run = NewRootRun {
        run_id: run_id.clone(),
        workspace_id: p.workspace_id,
        name: RUN_NAME.to_string(),
        source_type: METRIC_MONITOR_BACKFILL_SOURCE_TYPE.to_string(),
        metadata: Some(serde_json::json!({
            "trigger": "backfill",
            "monitor": r.monitor,
            "origins": r.origins,
            "every_days": r.every_days,
            "ahead": r.ahead,
        })),
        spec,
        policy: Some(backfill_policy()),
    };
    match queue.submit_root_once(txn, run, &key).await? {
        Enqueued::Queued => Ok(run_id),
        Enqueued::Joined { task_id, .. } => Ok(task_id),
    }
}

/// What a backfill built, as its run answers it: the operator's only view of how many
/// segments (stores) recorded and why the others did not. Counts only, no values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackfillSummary {
    /// The origins refitted.
    pub origins: usize,
    /// The monitor's segments: one per `group_by` value, or the monitor itself.
    pub segments: usize,
    /// Segments with a row in at least one command.
    pub segments_recorded: usize,
    /// (segment, origin) pairs whose scan failed with anything but a read.
    pub failed_scans: usize,
    /// (segment, origin) pairs whose forward fit failed.
    pub fit_failures: usize,
    /// (segment, origin) pairs whose scan forecast nothing ahead without failing: too little
    /// history to fit yet.
    pub warming_up: usize,
    /// Record commands built, one per origin with any row.
    pub commands: usize,
    /// Rows across those commands.
    pub rows: usize,
}

impl std::fmt::Display for BackfillSummary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} of {} segments recorded over {} origins; skipped (segment, origin) pairs: {} \
             failed scans, {} forward-fit failures, {} warming up; {} record commands, {} rows",
            self.segments_recorded,
            self.segments,
            self.origins,
            self.failed_scans,
            self.fit_failures,
            self.warming_up,
            self.commands,
            self.rows,
        )
    }
}

/// A backfill's commands and what it built, counted.
#[derive(Debug)]
pub struct Backfill {
    pub commands: Vec<RecordCommand>,
    pub summary: BackfillSummary,
}

/// Every origin's commands, oldest origin first: each origin's scan, then its
/// [`backfill_commands`]. A segment whose forward fit failed, or whose scan failed with
/// anything but a read (a fit, a bucket label), records nothing at that origin; each is
/// warned once per backfill, as a count, and counted in the summary. A read failure fails
/// the backfill (retryable); every (segment, origin) pair failing, or no command at all,
/// fails it for good.
pub async fn commands_for(
    runner: Arc<dyn MetricTreeRunner>,
    p: &BackfillPayload,
) -> Result<Backfill, BackfillError> {
    let built = build_commands(runner, p).await?;
    log_forward_fit_failures(p.workspace_id, built.summary.fit_failures);
    log_failed_scans(p.workspace_id, built.summary.failed_scans);
    Ok(built)
}

/// [`commands_for`], unlogged.
async fn build_commands(
    runner: Arc<dyn MetricTreeRunner>,
    p: &BackfillPayload,
) -> Result<Backfill, BackfillError> {
    let segments = segments(&runner, &p.monitor).await?;
    let mut cmds = Vec::new();
    let mut tally = Tally::default();
    for origin in origins(p.now, &p.request) {
        let at = Origin {
            at: origin,
            ahead: p.request.ahead as usize,
        };
        let outcomes = scan_origin(&runner, &segments, at, &mut tally).await?;
        cmds.extend(backfill_commands(p.workspace_id, &outcomes, origin));
    }
    let pairs = segments.len() * p.request.origins as usize;
    if let Some(last) = tally.last_failure.take()
        && pairs > 0
        && tally.failed_scans == pairs
    {
        return Err(BackfillError::EveryScanFailed { pairs, last });
    }
    let summary = summarize(&tally, segments.len(), p.request.origins as usize, &cmds);
    if cmds.is_empty() {
        return Err(BackfillError::RecordedNothing(summary));
    }
    Ok(Backfill {
        commands: cmds,
        summary,
    })
}

/// The counts a run answers with: `tally`'s skips, and the segments and rows in `cmds`.
fn summarize(
    tally: &Tally,
    segments: usize,
    origins: usize,
    cmds: &[RecordCommand],
) -> BackfillSummary {
    let recorded: std::collections::BTreeSet<_> = cmds
        .iter()
        .flat_map(|c| c.rows.iter().map(|r| &r.dims))
        .collect();
    BackfillSummary {
        origins,
        segments,
        segments_recorded: recorded.len(),
        failed_scans: tally.failed_scans,
        fit_failures: tally.fit_failures,
        warming_up: tally.warming_up,
        commands: cmds.len(),
        rows: cmds.iter().map(|c| c.rows.len()).sum(),
    }
}

/// What a backfill's scans skipped.
#[derive(Debug, Default)]
struct Tally {
    /// (segment, origin) pairs whose forward fit failed.
    fit_failures: usize,
    /// (segment, origin) pairs whose scan forecast nothing ahead without failing.
    warming_up: usize,
    /// (segment, origin) pairs whose scan failed with anything but a read.
    failed_scans: usize,
    /// The last such failure's text, for when every pair failed.
    last_failure: Option<String>,
}

/// The skipped scans, warned once per backfill: a count, no values.
fn log_failed_scans(workspace_id: Uuid, failed: usize) {
    if failed == 0 {
        return;
    }
    tracing::warn!(
        target: "metric_monitoring",
        %workspace_id,
        failed,
        "monitor backfill: the monitor scan failed for {failed} (segment, origin) pairs; they \
         recorded nothing at those origins"
    );
}

/// `monitor`'s segments: one per value of its `group_by`, or itself.
async fn segments(
    runner: &Arc<dyn MetricTreeRunner>,
    monitor: &MonitorEntry,
) -> Result<Vec<MonitorEntry>, BackfillError> {
    let Some(dim) = monitor.group_by.clone() else {
        return Ok(vec![monitor.clone()]);
    };
    let values = runner
        .get_dimension_values(dim.clone(), monitor.measure.clone(), monitor.lookback_days)
        .await
        .map_err(ScanError::FetchSeries)?;
    Ok(values
        .into_iter()
        .map(|v| monitor.segment_for(&dim, v))
        .collect())
}

/// One origin of a backfill: the scan's `now`, and how far it forecasts.
#[derive(Debug, Clone, Copy)]
struct Origin {
    at: DateTime<Utc>,
    ahead: usize,
}

/// Each segment scanned at `origin`, concurrently, as a scan runs its monitors, in segment
/// order; what it skipped goes on `tally`. A warming-up segment scores nothing and records
/// nothing. A segment whose scan fails is skipped and counted, as the live scan collects a
/// monitor's failure without failing the rest, unless the failure is a read
/// (`FetchSeries`), which fails the origin so the task retries.
async fn scan_origin(
    runner: &Arc<dyn MetricTreeRunner>,
    segments: &[MonitorEntry],
    origin: Origin,
    tally: &mut Tally,
) -> Result<Vec<MonitorOutcome>, BackfillError> {
    let mut set = tokio::task::JoinSet::new();
    for (i, entry) in segments.iter().cloned().enumerate() {
        let runner = runner.clone();
        set.spawn(
            async move {
                let scan = scan_one(runner, &entry, origin.at, None, origin.ahead).await;
                (i, entry, scan)
            }
            .in_current_span(),
        );
    }
    let mut outcomes = Vec::with_capacity(segments.len());
    while let Some(joined) = set.join_next().await {
        let (i, entry, scan) = joined.map_err(|e| BackfillError::Panicked(e.to_string()))?;
        let scan = match scan {
            Ok(scan) => scan,
            Err(e @ ScanError::FetchSeries(_)) => return Err(e.into()),
            Err(e) => {
                tally.failed_scans += 1;
                tally.last_failure = Some(e.to_string());
                continue;
            }
        };
        tally.fit_failures += usize::from(scan.ahead_failed);
        tally.warming_up += usize::from(!scan.ahead_failed && scan.ahead.is_empty());
        outcomes.push((
            i,
            MonitorOutcome {
                entry,
                anomalies: vec![],
                coverage: scan.coverage,
                holdout: vec![],
                ahead: scan.ahead,
                test_start: scan.test_start,
            },
        ));
    }
    outcomes.sort_by_key(|(i, _)| *i);
    Ok(outcomes.into_iter().map(|(_, o)| o).collect())
}

/// Submit each command through the live scan's keyed submit, each in a transaction of its
/// own. A command a live `airdynamic_record` task already holds joins it. Returns how many
/// were queued; the first failure stops the rest (a retry submits them again).
pub async fn submit_all(
    db: &DatabaseConnection,
    queue: &dyn RunQueue<DatabaseTransaction>,
    cmds: Vec<RecordCommand>,
) -> Result<usize, BackfillError> {
    let mut queued = 0;
    for cmd in cmds {
        if let Enqueued::Queued = submit(db, queue, cmd).await? {
            queued += 1;
        }
    }
    Ok(queued)
}
