//! Anomaly monitors as an Airdynamic producer: a monitor with
//! `record_forecasts: true` turns each scan's scored points into
//! [`RecordCommand`]s and queues them as `airdynamic_record` tasks, which
//! Airdynamic's executor routes into every world declaring `anomaly_monitor`.
//!
//! - [`steps_ahead`] is how far a recording monitor forecasts (R8), so a scan
//!   runs the forward fit only for monitors that record.
//! - [`commands`] is pure: one command per distinct [`config_hash`] (R9), so
//!   one per monitor, its rows every segment's hold-out and forward points,
//!   issued at R7's instants. A segment's entity rides in its rows' `dims`.
//! - [`enqueue_records`] queues each command in a transaction of its own (A6),
//!   once per content digest while it is live (R15). A record never fails the
//!   scan: a failed submit is logged and dropped.
//! - [`backfill_commands`] is [`commands`] for one past origin of a history
//!   backfill (Call 66, [`crate::backfill`]): forward rows only, issued at the
//!   first step past the origin's last trusted bucket.
//!
//! What cannot be recorded is skipped and counted in one log line per scan:
//! a month monitor (Airdynamic's `Step` has no month), a week monitor whose
//! weeks do not start on Monday (Airdynamic's weeks do), a monitor whose
//! filters are not one value each (no `dims` map says what it measures), and an
//! ungrouped monitor with no filter (empty `dims` name no entity). A scan's
//! forward-fit failures are warned once too ([`log_forward_fit_failures`]).

use std::collections::BTreeMap;

use agentic_core::delegation::{BackoffStrategy, RetryPolicy, TaskPolicy, TaskSpec};
use agentic_core::run_queue::{NewRootRun, RunQueue};
use agentic_core::task_queue::{DedupeKey, Enqueued};
use chrono::{DateTime, Datelike, Utc, Weekday};
use chrono_tz::Tz;
use oxy_airdynamic_wire::command::{
    AIRDYNAMIC_RECORD_KIND, At, CommandGrain, CommandRow, Dist, MONITOR_PRODUCER, PERIOD_FORMAT,
    RECORD_BACKOFF_INITIAL_MS, RECORD_BACKOFF_MAX_MS, RECORD_MAX_RETRIES, RECORD_RETRYABLE,
    RecordCommand, chunk, hex, record_digest,
};
use oxy_airdynamic_wire::hash::{Encoder, h128};
use oxy_airdynamic_wire::world::Step;
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, TransactionTrait};
use uuid::Uuid;

use crate::config::{Granularity, MonitorEntry, MonitorFilter, WeekStart};
use crate::detect::{INTERVAL_LEVEL, ScoredPoint};
use crate::service::{
    MonitorOutcome, default_test_window, effective_lookback, lookback_period,
    resolve_local_midnight,
};

/// The model every monitor fits (MSTL + AutoETS "ZZN"), hashed into
/// [`config_hash`] so a model change reads as a new configuration.
pub const MODEL_ID: &str = "mstl_autoets_zzn";
/// The `model_version` every monitor command carries (R9).
pub const MODEL_VERSION: &str = "1";
/// What the run is called in the Orchestrator Dashboard.
const RUN_NAME: &str = "Airdynamic record";

/// Airdynamic's step for this monitor's grain, when it has one: a day, or a
/// week starting Monday. `None` for a month or a Sunday week.
pub(crate) fn step_of(entry: &MonitorEntry) -> Option<Step> {
    match (entry.granularity, entry.effective_week_start()) {
        (Granularity::Day, _) => Some(Step::Day),
        (Granularity::Week, WeekStart::Monday) => Some(Step::Week),
        _ => None,
    }
}

fn step_millis(step: Step) -> i64 {
    match step {
        Step::Hour => 3_600_000,
        Step::Day => 86_400_000,
        Step::Week => 7 * 86_400_000,
    }
}

/// How many buckets past the last complete one a monitor forecasts (R8):
/// `ceil(freshness / grain) + default_test_window(grain)`, which leaves
/// `default_test_window` live steps whatever the freshness. Zero for a monitor
/// that does not record, whose grain Airdynamic cannot take, or that names no
/// entity (no filter, so empty `dims`: [`commands`] records nothing for it), so
/// the scan skips the forward fit for it.
pub fn steps_ahead(entry: &MonitorEntry) -> usize {
    let records = entry.records_forecasts() && !entry.filters.is_empty();
    let Some(step) = step_of(entry).filter(|_| records) else {
        return 0;
    };
    let fresh = entry.effective_freshness().num_milliseconds().max(0);
    let per = step_millis(step);
    let behind = (fresh + per - 1) / per;
    usize::try_from(behind).unwrap_or(0) + default_test_window(entry.granularity)
}

/// R9: lowercase hex of `h128` over a canonical encoding of what changes the
/// forecast: measure, time dimension, granularity, the monitor's fixed
/// filters, the dimension it groups by, effective lookback (days),
/// seasonality, effective timezone, effective freshness, week start, test
/// window and [`MODEL_ID`]. Not sensitivity, direction, label or notify: they
/// gate and word a flag, not the forecast.
///
/// The hash is a model identity in Airdynamic, so it names the monitor, not a
/// segment: `entry.filters` must be the monitor's fixed filters (a segment's
/// group filter removed) and `group_by` its fan-out dimension. A segment's
/// group value rides in each row's `dims`, never in the hash, so every
/// segment of one monitor is one model.
pub fn config_hash(entry: &MonitorEntry, group_by: Option<&str>) -> String {
    let mut e = Encoder::new();
    e.str(MODEL_ID);
    e.str(&entry.measure);
    e.str(&entry.time_dimension);
    e.str(entry.granularity.airlayer_str());
    e.str(&MonitorFilter::key_for(&entry.filters));
    match group_by {
        Some(dim) => {
            e.u8(1);
            e.str(dim);
        }
        None => e.u8(0),
    }
    e.i64(effective_lookback(entry).num_days());
    let seasonality = entry.effective_seasonality();
    e.i64(seasonality.len() as i64);
    for p in seasonality {
        e.i64(p as i64);
    }
    e.str(entry.effective_timezone().name());
    e.i64(entry.effective_freshness().num_milliseconds());
    e.str(match entry.effective_week_start() {
        WeekStart::Monday => "monday",
        WeekStart::Sunday => "sunday",
    });
    e.i64(default_test_window(entry.granularity) as i64);
    hex(&h128(&e.finish()))
}

/// The monitor a segment was fanned out of: its fixed filters (the group
/// filter `segment_for` appended last, removed) and its `group_by` dimension.
fn declared(segment: &MonitorEntry) -> (MonitorEntry, Option<String>) {
    let mut monitor = segment.clone();
    let group_by = monitor.grouped_by.take();
    if group_by.is_some() {
        monitor.filters.pop();
    }
    (monitor, group_by)
}

/// The segment's dimension values, one per filter. `None` when a filter holds
/// more than one value or two filters on one member disagree: no single
/// `{member: value}` map says what such a series measures.
fn dims_of(entry: &MonitorEntry) -> Option<BTreeMap<String, String>> {
    let mut dims = BTreeMap::new();
    for f in &entry.filters {
        let [value] = f.values.as_slice() else {
            return None;
        };
        if let Some(prev) = dims.insert(f.member.clone(), value.clone())
            && &prev != value
        {
            return None;
        }
    }
    Some(dims)
}

/// R7, forward rows: the UTC instant of the local start of the step holding
/// `now`, in the monitor's timezone.
fn step_start(now: DateTime<Utc>, step: Step, tz: Tz) -> DateTime<Utc> {
    let mut date = now.with_timezone(&tz).date_naive();
    if step == Step::Week {
        date -= chrono::Duration::days(i64::from(date.weekday().num_days_from_monday()));
    }
    resolve_local_midnight(date, tz)
}

fn micros(at: DateTime<Utc>) -> i64 {
    at.timestamp_micros()
}

/// What a scan could not record, logged once.
#[derive(Debug, Default, PartialEq, Eq)]
struct Skipped {
    /// Month monitors, and week monitors whose weeks do not start Monday.
    grain: usize,
    /// Monitors whose filters are not one value each.
    dims: usize,
    /// Ungrouped monitors with no filter: empty `dims` name no entity, so the
    /// router would skip every row (`no_entity`).
    ungrouped: usize,
    /// Rows with a non-finite mean or bound (A5).
    rows: usize,
    /// A backfill's forward rows for a bucket before its issue step: the
    /// segment's data ended before the origin's last trusted bucket, so its
    /// forecast starts early, and those rows would carry a negative horizon.
    early: usize,
}

impl Skipped {
    fn log(&self, workspace_id: Uuid) {
        if *self == Self::default() {
            return;
        }
        tracing::info!(
            target: "metric_monitoring",
            %workspace_id,
            unsupported_grain = self.grain,
            unroutable_filters = self.dims,
            ungrouped = self.ungrouped,
            non_finite_rows = self.rows,
            early_rows = self.early,
            "airdynamic record: skipped {} monitors Airdynamic's grains cannot take (month, or \
             a week not starting Monday), {} whose filters are not one value each, {} that name \
             no entity (no group_by, no filter), {} non-finite rows and {} backfill rows before \
             their issue step",
            self.grain,
            self.dims,
            self.ungrouped,
            self.rows,
            self.early,
        );
    }
}

/// A scan's forward-fit failures (`ScanResult::forward_fit_failures`), warned
/// once per scan: those segments recorded hold-out rows and no forward rows.
pub fn log_forward_fit_failures(workspace_id: Uuid, failures: usize) {
    if failures == 0 {
        return;
    }
    tracing::warn!(
        target: "metric_monitoring",
        %workspace_id,
        failures,
        "airdynamic record: the forward fit failed for {failures} segments; they recorded no \
         forward rows this scan"
    );
}

/// The commands a scan records: one per distinct [`config_hash`] among the
/// outcomes whose monitor records forecasts, so one per monitor, then
/// [`chunk`]ed. A segment with nothing scored adds nothing, and a monitor with
/// no rows queues nothing.
///
/// Each segment's rows are its hold-out points (each issued at the training
/// cutoff, its first test bucket's start) then its forward points (issued at
/// the command's `issued_at_us`, R7), in time order; segments are ordered by
/// `dims`. `series` is the measure, `dims` the segment's filters, and the
/// grain the monitor's step and effective timezone.
pub fn commands(
    workspace_id: Uuid,
    outcomes: &[MonitorOutcome],
    now: DateTime<Utc>,
) -> Vec<RecordCommand> {
    let (cmds, skipped) = build(workspace_id, outcomes, Issue::Live(now));
    skipped.log(workspace_id);
    cmds
}

/// The commands one origin of a history backfill records (Call 66): what
/// [`commands`] builds from a scan run with `now = origin`, except that the
/// hold-out rows are left out and every command is issued at the step after
/// the origin's last trusted bucket, the bucket the scan's own cutoff
/// (`lookback_period`) leaves out first, in the monitor's zone. So a forecast
/// `h` steps past the origin's last trusted bucket lands at Airdynamic
/// horizon `h − 1`. A forward row for a bucket before that step (a segment
/// whose data ended early) is dropped and counted.
pub fn backfill_commands(
    workspace_id: Uuid,
    outcomes: &[MonitorOutcome],
    origin: DateTime<Utc>,
) -> Vec<RecordCommand> {
    let (cmds, skipped) = build(workspace_id, outcomes, Issue::Backfill(origin));
    skipped.log(workspace_id);
    cmds
}

/// When a command is issued, and which rows it carries.
#[derive(Debug, Clone, Copy)]
enum Issue {
    /// A live scan at `now`: hold-out and forward rows, issued at the step
    /// holding `now` (R7).
    Live(DateTime<Utc>),
    /// A backfill origin: forward rows only, issued at the step after the
    /// origin's last trusted bucket.
    Backfill(DateTime<Utc>),
}

impl Issue {
    /// The instant a segment's command is issued at.
    fn at(self, entry: &MonitorEntry, step: Step, tz: Tz) -> DateTime<Utc> {
        match self {
            Issue::Live(now) => step_start(now, step, tz),
            Issue::Backfill(origin) => {
                let first_untrusted = lookback_period(origin, entry).end;
                step_start(resolve_local_midnight(first_untrusted, tz), step, tz)
            }
        }
    }
}

/// [`commands`], and what it skipped, unlogged.
fn build(
    workspace_id: Uuid,
    outcomes: &[MonitorOutcome],
    issue: Issue,
) -> (Vec<RecordCommand>, Skipped) {
    let mut skipped = Skipped::default();
    let mut monitors: BTreeMap<String, Monitor> = BTreeMap::new();
    for outcome in outcomes.iter().filter(|o| o.entry.records_forecasts()) {
        let Some(segment) = segment_rows(workspace_id, outcome, issue, &mut skipped) else {
            continue;
        };
        // Filtered before the dedupe, so a segment whose rows were all dropped
        // cannot shadow a twin that has rows.
        if segment.rows.is_empty() {
            continue;
        }
        let monitor = monitors
            .entry(segment.head.config_hash.clone())
            .or_insert_with(|| Monitor {
                head: segment.head,
                segments: BTreeMap::new(),
            });
        // Two monitors differing only in what the hash leaves out forecast a
        // segment identically: keep one.
        monitor.segments.entry(segment.dims).or_insert(segment.rows);
    }
    let cmds = monitors
        .into_values()
        .map(|m| RecordCommand {
            rows: m.segments.into_values().flatten().collect(),
            ..m.head
        })
        .flat_map(chunk)
        .collect();
    (cmds, skipped)
}

/// One monitor's command so far: its shared fields, and each segment's rows.
struct Monitor {
    head: RecordCommand,
    segments: BTreeMap<BTreeMap<String, String>, Vec<CommandRow>>,
}

/// One segment's rows, and the command fields its monitor shares.
struct Segment {
    head: RecordCommand,
    dims: BTreeMap<String, String>,
    rows: Vec<CommandRow>,
}

/// The rows' shared fields.
struct RowShape<'a> {
    series: &'a str,
    dims: &'a BTreeMap<String, String>,
    tz: Tz,
}

impl RowShape<'_> {
    /// A row for `p`, or `None` when a number is not finite (A5).
    fn row(&self, p: &ScoredPoint, issued_at_us: Option<i64>) -> Option<CommandRow> {
        let finite = [p.expected, p.lower, p.upper].iter().all(|v| v.is_finite());
        finite.then(|| CommandRow {
            series: self.series.to_string(),
            dims: self.dims.clone(),
            at: At::PeriodStart {
                local: self.local_start(p),
            },
            dist: Dist::NormalBand {
                mean: p.expected,
                lo: p.lower,
                hi: p.upper,
                level: INTERVAL_LEVEL,
            },
            issued_at_us,
        })
    }

    /// The period's local civil start: its local date at midnight, even where
    /// a DST gap moved the instant off midnight.
    fn local_start(&self, p: &ScoredPoint) -> String {
        let date = p.period_start.with_timezone(&self.tz).date_naive();
        date.and_time(chrono::NaiveTime::MIN)
            .format(PERIOD_FORMAT)
            .to_string()
    }
}

fn segment_rows(
    workspace_id: Uuid,
    outcome: &MonitorOutcome,
    issue: Issue,
    skipped: &mut Skipped,
) -> Option<Segment> {
    let entry = &outcome.entry;
    let tz = entry.effective_timezone();
    let Some(step) = step_of(entry).filter(|s| weeks_start_monday(*s, outcome, tz)) else {
        skipped.grain += 1;
        return None;
    };
    let Some(dims) = dims_of(entry) else {
        skipped.dims += 1;
        return None;
    };
    if dims.is_empty() {
        skipped.ungrouped += 1;
        return None;
    }
    let shape = RowShape {
        series: &entry.measure,
        dims: &dims,
        tz,
    };
    let issued_at = issue.at(entry, step, tz);
    let rows = rows_of(&shape, outcome, issue, issued_at, skipped);
    let (monitor, group_by) = declared(entry);
    let head = RecordCommand {
        workspace_id,
        producer: MONITOR_PRODUCER.to_string(),
        model_version: MODEL_VERSION.to_string(),
        config_hash: config_hash(&monitor, group_by.as_deref()),
        issued_at_us: micros(issued_at),
        grain: CommandGrain {
            step,
            timezone: Some(tz.name().to_string()),
        },
        rows: Vec::new(),
    };
    Some(Segment { head, dims, rows })
}

/// A segment's rows. Live: its hold-out points, each issued at the training
/// cutoff, then its forward points. Backfill: its forward points from
/// `issued_at` on.
fn rows_of(
    shape: &RowShape<'_>,
    outcome: &MonitorOutcome,
    issue: Issue,
    issued_at: DateTime<Utc>,
    skipped: &mut Skipped,
) -> Vec<CommandRow> {
    // R7: the training cutoff is the first test bucket's start, whether or not
    // that bucket's point survived.
    let cutoff = outcome.test_start.map(micros);
    let held: &[ScoredPoint] = match issue {
        Issue::Live(_) => &outcome.holdout,
        Issue::Backfill(_) => &[],
    };
    let ahead: Vec<&ScoredPoint> = match issue {
        Issue::Live(_) => outcome.ahead.iter().collect(),
        Issue::Backfill(_) => outcome
            .ahead
            .iter()
            .filter(|p| p.period_start >= issued_at)
            .collect(),
    };
    skipped.early += outcome.ahead.len() - ahead.len();
    let held = held.iter().map(|p| shape.row(p, cutoff));
    let ahead = ahead.into_iter().map(|p| shape.row(p, None));
    let all: Vec<Option<CommandRow>> = held.chain(ahead).collect();
    let rows: Vec<CommandRow> = all.iter().flatten().cloned().collect();
    skipped.rows += all.len() - rows.len();
    rows
}

/// A week monitor's buckets are labelled by the warehouse dialect, not by
/// `week_start`; a BigQuery or MySQL source labels Sundays even when the file
/// says Monday. Such a monitor is skipped too.
fn weeks_start_monday(step: Step, outcome: &MonitorOutcome, tz: Tz) -> bool {
    step != Step::Week
        || outcome
            .holdout
            .iter()
            .chain(&outcome.ahead)
            .all(|p| p.period_start.with_timezone(&tz).weekday() == Weekday::Mon)
}

/// A record command's retry policy (A2): what
/// `oxy_api_airdynamic::record_task::record_policy()` builds, from the wire's
/// constants, since this crate cannot name that one.
pub fn record_policy() -> TaskPolicy {
    TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries: RECORD_MAX_RETRIES,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: RECORD_BACKOFF_INITIAL_MS,
                max_delay_ms: RECORD_BACKOFF_MAX_MS,
            },
            retry_on: vec![RECORD_RETRYABLE.to_string()],
        }),
        fallback_targets: Vec::new(),
    }
}

/// Queue each command as an `airdynamic_record` task, each in a transaction
/// of its own (A6), at most once per content digest while its task is live
/// (R15). Never fails the caller: a failed submit is logged and dropped, and a
/// command a live task already holds is logged at debug.
pub async fn enqueue_records(
    db: &DatabaseConnection,
    queue: &dyn RunQueue<DatabaseTransaction>,
    cmds: Vec<RecordCommand>,
) {
    for cmd in cmds {
        let workspace_id = cmd.workspace_id;
        match submit(db, queue, cmd).await {
            Ok(Enqueued::Queued) => {}
            Ok(Enqueued::Joined { task_id, .. }) => tracing::debug!(
                target: "metric_monitoring",
                %workspace_id,
                %task_id,
                "airdynamic record: the same command is already queued"
            ),
            Err(e) => tracing::warn!(
                target: "metric_monitoring",
                %workspace_id,
                error = %e,
                "airdynamic record: could not queue a command; the next scan records again"
            ),
        }
    }
}

/// One command's run and task, in their own transaction: committed when
/// queued, rolled back when joined or refused. The keyed submit the live
/// scan's [`enqueue_records`] and a backfill ([`crate::backfill`]) share.
pub(crate) async fn submit(
    db: &DatabaseConnection,
    queue: &dyn RunQueue<DatabaseTransaction>,
    cmd: RecordCommand,
) -> Result<Enqueued, DbErr> {
    let workspace_id = cmd.workspace_id;
    let digest = record_digest(&cmd);
    let spec = TaskSpec::Custom {
        kind: AIRDYNAMIC_RECORD_KIND.to_string(),
        payload: serde_json::to_value(&cmd).map_err(|e| DbErr::Custom(e.to_string()))?,
    };
    let key = DedupeKey::for_spec(&spec, &[&workspace_id.to_string(), &digest]);
    let run = NewRootRun {
        run_id: Uuid::new_v4().to_string(),
        workspace_id,
        name: RUN_NAME.to_string(),
        source_type: AIRDYNAMIC_RECORD_KIND.to_string(),
        metadata: Some(serde_json::json!({ "trigger": "monitor_scan" })),
        spec,
        policy: Some(record_policy()),
    };
    let txn = db.begin().await?;
    match queue.submit_root_once(&txn, run, &key).await {
        Ok(Enqueued::Queued) => {
            txn.commit().await?;
            Ok(Enqueued::Queued)
        }
        Ok(joined) => {
            txn.rollback().await?;
            Ok(joined)
        }
        Err(e) => {
            let _ = txn.rollback().await;
            Err(DbErr::Custom(e.to_string()))
        }
    }
}

#[cfg(test)]
mod tests;
