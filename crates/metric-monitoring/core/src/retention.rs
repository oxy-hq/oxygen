//! Retention for `metric_anomalies`: a closed insight leaves the Insights Inbox
//! once nobody has touched it for the window, with its ledger row.
//!
//! **The window** is `OXY_ANOMALY_RETENTION_DAYS`, 90 by default (a product
//! decision, 2026-12-16: a closed insight stays readable for 90 days), parsed
//! with the rest of the boot config (`oxy_surface_core::config::anomaly_retention`)
//! and handed in by the fleet job that runs this
//! (`oxy_api_metric_monitoring::anomaly_retention`).
//!
//! **The unit is the event, never the row.** Every bucket of an event goes
//! together, or none does: a sweep that took some buckets of a live event would
//! show the inbox a shortened event, and one that took the last bucket of an
//! event a scan could still continue would make the next flagged bucket open,
//! and announce, a new one. A row with no `event_id` (the analytics agent's
//! `detect_anomalies`, and rows from before events existed) is an event of one,
//! as the inbox already reads it (`COALESCE(event_id, id)`).
//!
//! **What expires** ([`expired`]): an event all of whose buckets are
//!
//! - **closed**: dismissed or acknowledged, none still `new`. An unread insight
//!   is never deleted, however old; that includes an agent's row nobody has
//!   acknowledged.
//! - **untouched for the window**: the newest `updated_at` is older than it. A
//!   status write and a scan that re-scores a bucket both stamp it, so the 90
//!   days run from when the insight was closed, and a bucket a scan still sees
//!   (a stale table whose last week is scored every day, a dismissed bucket
//!   included) is never deleted only to be filed again as `new` the next day.
//! - **about a period past the window, and past the continuation horizon**:
//!   the newest `period_end` is older than the window, and older than the
//!   horizon of its grain ([`continuation_horizon_days`]), so that no bucket the
//!   ledger would still announce can continue the event. Daily and weekly
//!   events reach that inside 90 days; a monthly one needs 138.
//!
//! **The ledger goes with the event.** `metric_anomaly_notifications` is pruned
//! by "its event has no bucket left" (`notify::ledger::prune`), never by age,
//! and that prune runs only in a workspace's delivery task. So the sweep prunes
//! the rows of the events it just deleted itself, in a second statement, with
//! the same "no bucket left" test: a bucket a scan added to the event between
//! the two keeps its row. A pass that dies between them leaves ledger rows that
//! name nothing (event ids are random, so never reused) for the next delivery
//! task's prune.
//!
//! **One pass is bounded**, as the inbox's is: a keyset walk over closed rows
//! past the window, in `(updated_at, id)` order
//! (`idx_metric_anomalies_closed_updated_at`, partial on `status <> 'new'`), at
//! most [`ROW_BATCH`] rows a batch, until a batch comes back short or
//! [`PASS_BUDGET`] is spent; the next pass starts again from the beginning. A
//! batch reads the events its rows belong to whole (`idx_metric_anomalies_workspace_event`),
//! decides each one, and deletes those that expired in one statement that
//! checks again, per row, that the bucket is not `new` and was not touched since
//! the cutoff, so a scan racing the sweep loses no bucket it just wrote.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset, Utc};
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, QueryResult, Statement};
use uuid::Uuid;

use crate::detect::CONTINUATION_GAP_BUCKETS;
use crate::notify::ledger::PERIOD_WINDOW_DAYS;

/// Rows one batch reads.
pub const ROW_BATCH: i64 = 1_000;
/// How long one pass may keep starting batches.
pub const PASS_BUDGET: Duration = Duration::from_secs(60);

/// What one pass did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SweepStats {
    /// Events deleted (a row with no `event_id` counts as one).
    pub events: u64,
    /// Bucket rows deleted.
    pub rows: u64,
    /// `metric_anomaly_notifications` rows deleted with their events.
    pub ledger: u64,
    /// Events read and kept: still open, touched within the window, or one a
    /// scan could still continue.
    pub kept: u64,
}

/// How much one pass may do. [`Limits::PRODUCTION`] in production; tests
/// shrink the batch to exercise the cursor.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub row_batch: i64,
    pub budget: Duration,
}

impl Limits {
    pub const PRODUCTION: Self = Self {
        row_batch: ROW_BATCH,
        budget: PASS_BUDGET,
    };
}

/// The longest bucket of a grain a scan runs at, in whole days.
fn longest_bucket_days(granularity: &str) -> Option<i64> {
    match granularity {
        "day" => Some(1),
        "week" => Some(7),
        "month" => Some(31),
        // `quarter` and anything else: only the analytics agent writes such
        // rows, and no scan continues them (a scan's grain is day, week or
        // month, and its lookups are scoped to its own grain).
        _ => None,
    }
}

/// How long after an event's newest bucket ends a scan could still flag a
/// bucket that both continues the event and is announced.
///
/// A bucket continues an event when it starts within
/// [`CONTINUATION_GAP_BUCKETS`] buckets of the event's newest one
/// (`persist::resolve_event_id`, and the band waiver in `detect`), and is
/// announced only when it is about a period that ended within
/// [`PERIOD_WINDOW_DAYS`] (`notify::ledger`). So an event whose newest bucket
/// ended longer ago than both together can no longer be continued by anything
/// the ledger would announce, and deleting it cannot make a new event of what
/// would have been its next bucket. Three of the longest bucket of the grain,
/// so a 92-day quarter of months is covered.
///
/// `None` for a grain no scan runs at.
pub fn continuation_horizon_days(granularity: &str) -> Option<i64> {
    longest_bucket_days(granularity)
        .map(|days| PERIOD_WINDOW_DAYS + CONTINUATION_GAP_BUCKETS as i64 * days)
}

/// The instants one pass decides by, as of `now`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cutoffs {
    now: DateTime<Utc>,
    window_days: i64,
}

impl Cutoffs {
    /// The cutoffs at `now` for a `window_days` window.
    pub fn at(now: DateTime<Utc>, window_days: u32) -> Self {
        Self {
            now,
            window_days: i64::from(window_days),
        }
    }

    /// An event touched at or after this is kept.
    pub fn touched_before(&self) -> DateTime<Utc> {
        self.now - chrono::Duration::days(self.window_days)
    }

    /// An event of `granularity` whose newest bucket ends at or after this is
    /// kept: the window, or the grain's continuation horizon when that is
    /// longer.
    pub fn period_ended_before(&self, granularity: &str) -> DateTime<Utc> {
        let horizon = continuation_horizon_days(granularity).unwrap_or(0);
        self.now - chrono::Duration::days(self.window_days.max(horizon))
    }
}

/// One event as the sweep reads it: all of its buckets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventSummary {
    /// Whether any bucket is still `new`.
    pub has_new: bool,
    /// The newest `updated_at` of its buckets.
    pub last_touched: DateTime<Utc>,
    /// The newest `period_end` of its buckets.
    pub newest_period_end: DateTime<Utc>,
    /// The grains its buckets were scanned at: one, unless the data is not
    /// what a scan writes, in which case the longest horizon of them decides.
    pub granularities: Vec<String>,
}

/// Whether the sweep deletes this event: closed, untouched for the window, and
/// about a period past both the window and its grain's continuation horizon.
pub fn expired(event: &EventSummary, cutoffs: &Cutoffs) -> bool {
    if event.has_new || event.last_touched >= cutoffs.touched_before() {
        return false;
    }
    let period_cutoff = event
        .granularities
        .iter()
        .map(|g| cutoffs.period_ended_before(g))
        .min()
        .unwrap_or_else(|| cutoffs.touched_before());
    event.newest_period_end < period_cutoff
}

/// One pass as of `now`, with a `window_days` window and the production
/// [`Limits`].
pub async fn sweep_once(
    db: &impl ConnectionTrait,
    now: DateTime<Utc>,
    window_days: u32,
) -> Result<SweepStats, DbErr> {
    sweep_with(db, now, window_days, Limits::PRODUCTION).await
}

/// [`sweep_once`] with `limits`.
pub async fn sweep_with(
    db: &impl ConnectionTrait,
    now: DateTime<Utc>,
    window_days: u32,
    limits: Limits,
) -> Result<SweepStats, DbErr> {
    // A zero window is every closed insight, one closed a second ago included.
    // The boot config never yields one, so this is a caller's bug; refuse it
    // rather than empty the inbox's closed tabs.
    if window_days == 0 {
        return Err(DbErr::Custom(
            "anomaly retention: a 0-day window would delete every closed insight".into(),
        ));
    }
    let cutoffs = Cutoffs::at(now, window_days);
    let started = Instant::now();
    let mut stats = SweepStats::default();
    let mut cursor = start();
    // Events already read and kept this pass: a long event's rows span
    // batches, and one decided once is not read whole again.
    let mut kept_events = BTreeSet::new();
    loop {
        let rows = read_batch(db, &cutoffs, cursor, limits.row_batch).await?;
        let read: Vec<Candidate> = rows.iter().map(candidate).collect::<Result<_, _>>()?;
        if let Some(last) = read.last() {
            cursor = (last.updated_at, last.id);
        }
        let mut batch = Batch::of(&read);
        batch
            .grouped
            .retain(|(w, e)| !kept_events.contains(&EventKey::Event(*w, *e)));
        let mut events = load_events(db, &batch.grouped).await?;
        events.extend(batch.lone);
        let (doomed, kept) = split(events, &cutoffs);
        stats.kept += kept.len() as u64;
        kept_events.extend(kept);
        if !doomed.is_empty() {
            delete(db, &doomed, &cutoffs, &mut stats).await?;
        }
        let full = rows.len() as i64 >= limits.row_batch;
        if !full {
            return Ok(stats);
        }
        if started.elapsed() >= limits.budget {
            tracing::info!(
                ?stats,
                "anomaly retention: the pass stopped on its time budget with more to read; \
                 the next pass continues"
            );
            return Ok(stats);
        }
    }
}

/// An event's identity: a scan's event, or a lone row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EventKey {
    /// The buckets a scan grouped: `(workspace_id, event_id)`.
    Event(Uuid, Uuid),
    /// A row with no `event_id`: an event of one, by its own id.
    Lone(Uuid),
}

/// The events of `events` that expire, and those that are kept.
pub fn split(
    events: BTreeMap<EventKey, EventSummary>,
    cutoffs: &Cutoffs,
) -> (Vec<EventKey>, Vec<EventKey>) {
    let (doomed, kept): (Vec<_>, Vec<_>) =
        events.into_iter().partition(|(_, e)| expired(e, cutoffs));
    (
        doomed.into_iter().map(|(k, _)| k).collect(),
        kept.into_iter().map(|(k, _)| k).collect(),
    )
}

/// A keyset position: nothing at or before it is read again this pass. Starts
/// before every row.
type Cursor = (DateTime<FixedOffset>, Uuid);

fn start() -> Cursor {
    (DateTime::<Utc>::UNIX_EPOCH.fixed_offset(), Uuid::nil())
}

/// A batch's read: closed rows untouched since `$1`, after the cursor
/// `($2, $3)`. `status <> 'new'` is the partial index's predicate, spelled the
/// same so the planner can use it.
const CANDIDATES_SQL: &str = "\
SELECT id, workspace_id, event_id, granularity, period_end, updated_at \
  FROM metric_anomalies \
 WHERE status <> 'new' AND updated_at < $1 AND (updated_at, id) > ($2, $3) \
 ORDER BY updated_at, id \
 LIMIT $4";

/// Every bucket of the events `($1[i], $2[i])`, summarised per event.
const EVENTS_SQL: &str = "\
SELECT workspace_id, event_id, \
       bool_or(status = 'new') AS has_new, \
       max(updated_at) AS last_touched, \
       max(period_end) AS newest_period_end, \
       array_agg(DISTINCT granularity) AS granularities \
  FROM metric_anomalies \
 WHERE (workspace_id, event_id) IN (SELECT * FROM unnest($1::uuid[], $2::uuid[])) \
 GROUP BY workspace_id, event_id";

/// Delete the events `($1[i], $2[i])` and the lone rows `$3`, each bucket only
/// while it is still closed and untouched since `$4`, and an event's buckets
/// only while **none** of its buckets is `new` or touched since `$4`: the
/// event was decided by an earlier statement ([`EVENTS_SQL`]), so a bucket
/// re-opened or re-scored since then keeps every sibling, not just itself.
/// (Under read committed a write that commits while this statement runs can
/// still slip past it; that window is this one statement, not the gap since
/// the event was read.)
const DELETE_SQL: &str = "\
WITH gone AS ( \
    DELETE FROM metric_anomalies a \
     WHERE a.status <> 'new' AND a.updated_at < $4 \
       AND ((a.workspace_id, a.event_id) IN (SELECT * FROM unnest($1::uuid[], $2::uuid[])) \
            OR (a.event_id IS NULL AND a.id = ANY($3::uuid[]))) \
       AND (a.event_id IS NULL OR NOT EXISTS ( \
            SELECT 1 FROM metric_anomalies s \
             WHERE s.workspace_id = a.workspace_id AND s.event_id = a.event_id \
               AND (s.status = 'new' OR s.updated_at >= $4))) \
    RETURNING a.id, a.event_id) \
SELECT count(*) AS rows, count(DISTINCT COALESCE(event_id, id)) AS events FROM gone";

/// The ledger rows of the events `($1[i], $2[i])` that have no bucket left.
const DELETE_LEDGER_SQL: &str = "\
DELETE FROM metric_anomaly_notifications n \
 WHERE (n.workspace_id, n.event_id) IN (SELECT * FROM unnest($1::uuid[], $2::uuid[])) \
   AND NOT EXISTS (\
     SELECT 1 FROM metric_anomalies a \
      WHERE a.workspace_id = n.workspace_id AND a.event_id = n.event_id)";

/// One row of [`CANDIDATES_SQL`].
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub event_id: Option<Uuid>,
    pub granularity: String,
    pub period_end: DateTime<FixedOffset>,
    pub updated_at: DateTime<FixedOffset>,
}

fn candidate(row: &QueryResult) -> Result<Candidate, DbErr> {
    Ok(Candidate {
        id: row.try_get("", "id")?,
        workspace_id: row.try_get("", "workspace_id")?,
        event_id: row.try_get("", "event_id")?,
        granularity: row.try_get("", "granularity")?,
        period_end: row.try_get("", "period_end")?,
        updated_at: row.try_get("", "updated_at")?,
    })
}

/// A batch's candidates, by event: the grouped events to read whole, and the
/// lone rows, which are whole already (the read found them closed).
#[derive(Debug, Default, PartialEq)]
pub struct Batch {
    pub grouped: BTreeSet<(Uuid, Uuid)>,
    pub lone: BTreeMap<EventKey, EventSummary>,
}

impl Batch {
    pub fn of(rows: &[Candidate]) -> Self {
        let mut batch = Self::default();
        for row in rows {
            match row.event_id {
                Some(event_id) => {
                    batch.grouped.insert((row.workspace_id, event_id));
                }
                None => {
                    batch.lone.insert(
                        EventKey::Lone(row.id),
                        EventSummary {
                            has_new: false,
                            last_touched: row.updated_at.to_utc(),
                            newest_period_end: row.period_end.to_utc(),
                            granularities: vec![row.granularity.clone()],
                        },
                    );
                }
            }
        }
        batch
    }
}

/// Two parallel arrays, for `unnest($1::uuid[], $2::uuid[])`.
fn pairs<'a>(keys: impl Iterator<Item = &'a (Uuid, Uuid)>) -> (Vec<Uuid>, Vec<Uuid>) {
    keys.map(|(w, e)| (*w, *e)).unzip()
}

async fn load_events(
    db: &impl ConnectionTrait,
    grouped: &BTreeSet<(Uuid, Uuid)>,
) -> Result<BTreeMap<EventKey, EventSummary>, DbErr> {
    let mut out = BTreeMap::new();
    if grouped.is_empty() {
        return Ok(out);
    }
    let (workspaces, events) = pairs(grouped.iter());
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            EVENTS_SQL,
            [workspaces.into(), events.into()],
        ))
        .await?;
    for row in rows {
        let last_touched: DateTime<FixedOffset> = row.try_get("", "last_touched")?;
        let newest: DateTime<FixedOffset> = row.try_get("", "newest_period_end")?;
        out.insert(
            EventKey::Event(
                row.try_get("", "workspace_id")?,
                row.try_get("", "event_id")?,
            ),
            EventSummary {
                has_new: row.try_get("", "has_new")?,
                last_touched: last_touched.to_utc(),
                newest_period_end: newest.to_utc(),
                granularities: row.try_get("", "granularities")?,
            },
        );
    }
    Ok(out)
}

async fn delete(
    db: &impl ConnectionTrait,
    doomed: &[EventKey],
    cutoffs: &Cutoffs,
    stats: &mut SweepStats,
) -> Result<(), DbErr> {
    let mut grouped = Vec::new();
    let mut lone = Vec::new();
    for key in doomed {
        match key {
            EventKey::Event(w, e) => grouped.push((*w, *e)),
            EventKey::Lone(id) => lone.push(*id),
        }
    }
    let (workspaces, events) = pairs(grouped.iter());
    let touched_before: DateTime<FixedOffset> = cutoffs.touched_before().fixed_offset();
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            DELETE_SQL,
            [
                workspaces.clone().into(),
                events.clone().into(),
                lone.into(),
                touched_before.into(),
            ],
        ))
        .await?;
    if let Some(row) = row {
        stats.rows += row.try_get::<i64>("", "rows")? as u64;
        stats.events += row.try_get::<i64>("", "events")? as u64;
    }
    // After the buckets, never before: a ledger row that went while its event
    // stayed would let the event's next bucket be announced again.
    if !grouped.is_empty() {
        stats.ledger += db
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                DELETE_LEDGER_SQL,
                [workspaces.into(), events.into()],
            ))
            .await?
            .rows_affected();
    }
    Ok(())
}

async fn read_batch(
    db: &impl ConnectionTrait,
    cutoffs: &Cutoffs,
    cursor: Cursor,
    limit: i64,
) -> Result<Vec<QueryResult>, DbErr> {
    let touched_before: DateTime<FixedOffset> = cutoffs.touched_before().fixed_offset();
    db.query_all_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        CANDIDATES_SQL,
        [
            touched_before.into(),
            cursor.0.into(),
            cursor.1.into(),
            limit.into(),
        ],
    ))
    .await
}

#[cfg(test)]
#[path = "retention_tests.rs"]
mod tests;
