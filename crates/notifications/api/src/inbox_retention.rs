//! Retention for the inbox: a notification older than the window leaves it,
//! with its send and what it said.
//!
//! **The window** is `OXY_NOTIFICATION_RETENTION_DAYS`, 30 by default (a
//! product decision, 2026-12-16: a person scrolls back 30 days), parsed with
//! the rest of the boot config (`oxy_surface_core::config::notification_retention`).
//! Read or unread makes no difference: the unread badge loses an old unread
//! notification with the row.
//!
//! **Where it runs.** A fleet job ([`JOB`]), claimed once per [`INTERVAL`]
//! across every process that runs singleton work
//! (`oxy_host_dispatch::fleet_claim`), not on every replica like the delivery
//! sweep ([`crate::delivery_retention`]): it opens connections to the orgs'
//! OLTP stores, as the app-events retention job does for event bodies, and one
//! fleet doing so per interval is enough. It needs no queued task: the
//! connection is opened from the control-plane handle through
//! `oxy_oltp::inbox`, the path that writes and reads the content, and only for
//! an org with content to delete.
//!
//! **What one pass does**, as of `now`, in batches, until a step runs out or
//! [`PASS_BUDGET`] is spent (the next pass continues):
//!
//! 1. **Sends.** `notification_sends` past the window, in `(created_at, id)`
//!    order (a keyset cursor, `idx_notification_sends_created_at`), at most
//!    [`SEND_BATCH`] a batch and no more than [`RECIPIENT_CAP`] inbox rows
//!    ([`within_recipient_cap`]). For each org in the batch with an app's
//!    send, **its content first**: `oxy_inbox.messages` rows by send id, from
//!    the org's store. Then, in **one statement** per batch, the sends' inbox
//!    rows (by `message_id`), their delivery rows with them (`ON DELETE
//!    CASCADE`), and the sends. A platform notice's send has no content (its
//!    words are rendered from its subject), so it costs no connection.
//! 2. **Stragglers.** Inbox rows past the window that no send leads to: rows
//!    from before sends existed (`message_id IS NULL`, their legacy text on the
//!    row itself) and rows of an app's send that went with the app (`apps` →
//!    `notification_sends` is `ON DELETE CASCADE`; the inbox rows are not, and
//!    their content is still in the store). Content first again, then the rows.
//!
//! **A send goes with its inbox rows, never before them**: both are deleted by
//! one statement, so an app's idempotency key (which lives on the send) is kept
//! exactly as long as the notification is. A retry with the same key after the
//! window therefore sends again.
//!
//! **A platform notice is never sent twice.** Its dedupe is "this person
//! already holds a row about this subject" (`oxy_notifications::platform::send`).
//! The statement that deletes a platform notice's row (an `oxy.*` kind with a
//! subject) also writes its key, ids and kinds only, to
//! `notification_notices_told`, which the send reads in the same statement as
//! `notifications`. That table is kept while the person and the org are.
//!
//! **Content is deleted before the rows that point at it, without a
//! transaction across the two.** The store is another database, so the two
//! cannot commit together, and holding a control-plane transaction open across
//! a connection to it is what session timeouts cut
//! (`internal-docs/postgres-session-limits.md`). Instead the order makes it
//! safe: deleting content again is a no-op, so a pass that dies between the
//! two leaves rows whose text is gone for one interval (the inbox reads such a
//! row as `title: null`), and the next pass deletes them. When an org's store
//! cannot be reached (or its tenant is not active) that org's rows are **kept**
//! for the next pass, so no text is ever left with nothing pointing at it. A
//! store that hangs rather than refusing is cut at [`ORG_STORE_TIMEOUT`] and
//! held the same way, and a held org is not asked again in that pass, so one
//! stalled store costs a pass ten seconds, not its budget. An org with no store
//! at all has no text to delete and is not held.
//!
//! **Several replicas**: the claim makes it one pass per interval; were two to
//! overlap, every step is idempotent (a deleted row deletes nothing, a key
//! already recorded is `ON CONFLICT DO NOTHING`). No step holds a transaction:
//! each control-plane batch is one statement.

use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset, Utc};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, QueryResult, Statement,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// The `fleet_job_claims` row the sweep claims each interval.
pub const JOB: &str = "notification_inbox_retention";
/// How often the sweep runs, across the fleet. A notification leaves the inbox
/// within about this long of its window ending.
pub const INTERVAL: Duration = Duration::from_secs(60 * 60);
/// Sends one batch reads.
pub const SEND_BATCH: i64 = 200;
/// The most inbox rows one statement deletes through its sends. A batch takes
/// sends while their recipients fit, and always at least one.
pub const RECIPIENT_CAP: i64 = 5_000;
/// Straggling inbox rows one batch reads.
pub const STRAGGLER_BATCH: i64 = 1_000;
/// How long one pass may keep starting batches.
pub const PASS_BUDGET: Duration = Duration::from_secs(60);

/// What one pass did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SweepStats {
    /// Sends deleted.
    pub sends: u64,
    /// Inbox rows deleted with their sends (step 1).
    pub notifications: u64,
    /// Inbox rows deleted that no send led to (step 2).
    pub stragglers: u64,
    /// Content rows deleted from the orgs' stores.
    pub contents: u64,
    /// Batches of one org kept because its store could not be reached.
    pub held: u64,
}

/// How much one pass may do. [`Limits::PRODUCTION`] in production; tests
/// shrink the batches to exercise the cursor.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub send_batch: i64,
    pub recipient_cap: i64,
    pub straggler_batch: i64,
    pub budget: Duration,
}

impl Limits {
    pub const PRODUCTION: Self = Self {
        send_batch: SEND_BATCH,
        recipient_cap: RECIPIENT_CAP,
        straggler_batch: STRAGGLER_BATCH,
        budget: PASS_BUDGET,
    };
}

/// Run [`sweep_once`] once per [`INTERVAL`] across the fleet until shutdown.
/// Start it on every process that runs singleton work: the claim makes it once
/// per interval.
pub fn spawn(db: DatabaseConnection, shutdown: CancellationToken, retention_days: u32) {
    let pass_db = db.clone();
    tokio::spawn(oxy_host_dispatch::fleet_claim::run_claimed(
        db,
        JOB,
        INTERVAL,
        shutdown.cancelled_owned(),
        move || {
            let db = pass_db.clone();
            async move {
                match sweep_once(&db, Utc::now(), retention_days).await {
                    Ok(stats) if stats == SweepStats::default() => {}
                    Ok(stats) => tracing::info!(?stats, "notification inbox retention swept"),
                    Err(e) => tracing::warn!(
                        error = %e,
                        "notification inbox retention failed; the next interval tries again"
                    ),
                }
            }
        },
    ));
}

/// One pass as of `now`, with a `retention_days` window and the production
/// [`Limits`].
pub async fn sweep_once(
    db: &DatabaseConnection,
    now: DateTime<Utc>,
    retention_days: u32,
) -> Result<SweepStats, DbErr> {
    sweep_with(db, now, retention_days, Limits::PRODUCTION).await
}

/// [`sweep_once`] with `limits`.
pub async fn sweep_with(
    db: &DatabaseConnection,
    now: DateTime<Utc>,
    retention_days: u32,
    limits: Limits,
) -> Result<SweepStats, DbErr> {
    // A zero window is every notification, ones being sent included. The
    // boot config never yields one, so this is a caller's bug; refuse it
    // rather than empty the inbox.
    if retention_days == 0 {
        return Err(DbErr::Custom(
            "inbox retention: a 0-day window would delete every notification".into(),
        ));
    }
    let cutoff = cutoff(now, retention_days);
    let started = Instant::now();
    let mut pass = Pass::default();
    sweep_sends(db, cutoff, limits, started, &mut pass).await?;
    sweep_stragglers(db, cutoff, limits, started, &mut pass).await?;
    Ok(pass.stats)
}

/// The instant before which a row is past a `retention_days` window at `now`.
pub fn cutoff(now: DateTime<Utc>, retention_days: u32) -> DateTime<FixedOffset> {
    (now - chrono::Duration::days(i64::from(retention_days))).fixed_offset()
}

/// How many of a batch's leading sends to take: while their recipients
/// (`recipients`, in order) add up to no more than `cap`, and always the first,
/// however many it told, so a batch always moves.
pub fn within_recipient_cap(recipients: &[i32], cap: i64) -> usize {
    let mut total: i64 = 0;
    for (i, r) in recipients.iter().enumerate() {
        total += i64::from((*r).max(0));
        if total > cap {
            return i.max(1);
        }
    }
    recipients.len()
}

/// Whether a step has more to do after a batch that read `read` rows of a
/// `limit`, took `taken` of them, and ran for `elapsed` of `budget`. A short
/// read is the last; a batch the cap cut short is not.
pub fn more_to_do(
    read: usize,
    limit: i64,
    taken: usize,
    elapsed: Duration,
    budget: Duration,
) -> bool {
    let read_all = (read as i64) < limit && taken == read;
    !read_all && elapsed < budget
}

/// One row a step deletes, and the content it points at in its org's store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expiring {
    pub id: Uuid,
    pub org_id: Uuid,
    /// The `oxy_inbox.messages` row: an app's notification's send. `None` for
    /// a platform notice or a legacy row, which keep no text in the store.
    pub content: Option<Uuid>,
}

/// The content ids to delete, per org: each org's distinct content, for one
/// connection per org.
pub fn content_by_org(rows: &[Expiring]) -> BTreeMap<Uuid, Vec<Uuid>> {
    let mut by_org: BTreeMap<Uuid, Vec<Uuid>> = BTreeMap::new();
    for row in rows {
        if let Some(content) = row.content {
            let ids = by_org.entry(row.org_id).or_default();
            if !ids.contains(&content) {
                ids.push(content);
            }
        }
    }
    by_org
}

/// Step 1's read: a batch of sends past `$1`, after the cursor `($2, $3)`.
const EXPIRED_SENDS_SQL: &str = "\
SELECT id, org_id, app_id IS NOT NULL AS has_content, recipients, created_at \
  FROM notification_sends \
 WHERE created_at < $1 AND (created_at, id) > ($2, $3) \
 ORDER BY created_at, id \
 LIMIT $4";

/// Step 1's delete: the sends `$1`, their inbox rows, and each platform
/// notice's key, in one statement. A platform notice is an `oxy.*` kind with
/// a subject (`oxy_notifications::platform::send`); an app's kind never wears
/// the prefix.
const DELETE_SENDS_SQL: &str = "\
WITH gone AS ( \
    DELETE FROM notifications WHERE message_id = ANY($1::uuid[]) \
    RETURNING user_id, org_id, kind, subject_kind, subject_id, created_at), \
told AS ( \
    INSERT INTO notification_notices_told \
           (user_id, org_id, kind, subject_kind, subject_id, told_at) \
    SELECT user_id, org_id, kind, subject_kind, subject_id, min(created_at) FROM gone \
     WHERE kind LIKE 'oxy.%' AND subject_kind IS NOT NULL AND subject_id IS NOT NULL \
     GROUP BY user_id, org_id, kind, subject_kind, subject_id \
    ON CONFLICT DO NOTHING), \
sends AS ( \
    DELETE FROM notification_sends WHERE id = ANY($1::uuid[]) RETURNING id) \
SELECT (SELECT count(*) FROM gone) AS notifications, (SELECT count(*) FROM sends) AS sends";

/// Step 2's read: inbox rows past `$1` that no send leads to, after the
/// cursor `($2, $3)`. An app's row whose send went with the app still points
/// at its content.
const STRAGGLERS_SQL: &str = "\
SELECT n.id, n.org_id, n.created_at, \
       CASE WHEN n.app_id IS NOT NULL THEN n.message_id END AS content \
  FROM notifications n \
 WHERE n.created_at < $1 AND (n.created_at, n.id) > ($2, $3) \
   AND (n.message_id IS NULL \
        OR NOT EXISTS (SELECT 1 FROM notification_sends s WHERE s.id = n.message_id)) \
 ORDER BY n.created_at, n.id \
 LIMIT $4";

/// Step 2's delete: the rows `$1`, and each platform notice's key.
const DELETE_STRAGGLERS_SQL: &str = "\
WITH gone AS ( \
    DELETE FROM notifications WHERE id = ANY($1::uuid[]) \
    RETURNING user_id, org_id, kind, subject_kind, subject_id, created_at), \
told AS ( \
    INSERT INTO notification_notices_told \
           (user_id, org_id, kind, subject_kind, subject_id, told_at) \
    SELECT user_id, org_id, kind, subject_kind, subject_id, min(created_at) FROM gone \
     WHERE kind LIKE 'oxy.%' AND subject_kind IS NOT NULL AND subject_id IS NOT NULL \
     GROUP BY user_id, org_id, kind, subject_kind, subject_id \
    ON CONFLICT DO NOTHING) \
SELECT count(*) AS notifications FROM gone";

/// A keyset position: nothing at or before it is read again this pass. Starts
/// before every row (nothing is stamped before 1970).
type Cursor = (DateTime<FixedOffset>, Uuid);

fn start() -> Cursor {
    (DateTime::<Utc>::UNIX_EPOCH.fixed_offset(), Uuid::nil())
}

/// One keyset batch of `sql` (`$1` the cutoff, `$2`/`$3` the cursor, `$4` the
/// limit).
async fn read_batch(
    db: &DatabaseConnection,
    sql: &str,
    cutoff: DateTime<FixedOffset>,
    cursor: Cursor,
    limit: i64,
) -> Result<Vec<QueryResult>, DbErr> {
    db.query_all_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        [
            cutoff.into(),
            cursor.0.into(),
            cursor.1.into(),
            limit.into(),
        ],
    ))
    .await
}

/// One row of [`EXPIRED_SENDS_SQL`]: the send, its recipients, its stamp.
fn expired_send(row: &QueryResult) -> Result<(Expiring, i32, DateTime<FixedOffset>), DbErr> {
    let id: Uuid = row.try_get("", "id")?;
    let has_content: bool = row.try_get("", "has_content")?;
    let send = Expiring {
        id,
        org_id: row.try_get("", "org_id")?,
        content: has_content.then_some(id),
    };
    Ok((
        send,
        row.try_get("", "recipients")?,
        row.try_get("", "created_at")?,
    ))
}

/// One row of [`STRAGGLERS_SQL`], and its stamp.
fn straggler(row: &QueryResult) -> Result<(Expiring, DateTime<FixedOffset>), DbErr> {
    let row_of = Expiring {
        id: row.try_get("", "id")?,
        org_id: row.try_get("", "org_id")?,
        content: row.try_get("", "content")?,
    };
    Ok((row_of, row.try_get("", "created_at")?))
}

/// Run a delete statement over `ids`; the counts it selected, by column.
async fn delete_by_ids(
    db: &DatabaseConnection,
    sql: &str,
    ids: Vec<Uuid>,
    columns: &[&str],
) -> Result<Vec<u64>, DbErr> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            [ids.into()],
        ))
        .await?;
    let Some(row) = row else {
        return Ok(vec![0; columns.len()]);
    };
    columns
        .iter()
        .map(|c| row.try_get::<i64>("", c).map(|n| n as u64))
        .collect()
}

async fn sweep_sends(
    db: &DatabaseConnection,
    cutoff: DateTime<FixedOffset>,
    limits: Limits,
    started: Instant,
    pass: &mut Pass,
) -> Result<(), DbErr> {
    let mut cursor = start();
    loop {
        let rows = read_batch(db, EXPIRED_SENDS_SQL, cutoff, cursor, limits.send_batch).await?;
        let read: Vec<_> = rows.iter().map(expired_send).collect::<Result<_, _>>()?;
        let recipients: Vec<i32> = read.iter().map(|(_, r, _)| *r).collect();
        let taken = within_recipient_cap(&recipients, limits.recipient_cap);
        if let Some((last, _, at)) = read.get(taken.wrapping_sub(1)) {
            cursor = (*at, last.id);
        }
        let batch: Vec<Expiring> = read.into_iter().take(taken).map(|(e, _, _)| e).collect();
        let ids = cleared(db, &batch, pass).await;
        if !ids.is_empty() {
            let counts =
                delete_by_ids(db, DELETE_SENDS_SQL, ids, &["notifications", "sends"]).await?;
            pass.stats.notifications += counts[0];
            pass.stats.sends += counts[1];
        }
        let elapsed = started.elapsed();
        if !more_to_do(rows.len(), limits.send_batch, taken, elapsed, limits.budget) {
            return Ok(());
        }
    }
}

async fn sweep_stragglers(
    db: &DatabaseConnection,
    cutoff: DateTime<FixedOffset>,
    limits: Limits,
    started: Instant,
    pass: &mut Pass,
) -> Result<(), DbErr> {
    let mut cursor = start();
    while started.elapsed() < limits.budget {
        let rows = read_batch(db, STRAGGLERS_SQL, cutoff, cursor, limits.straggler_batch).await?;
        let read: Vec<_> = rows.iter().map(straggler).collect::<Result<_, _>>()?;
        if let Some((last, at)) = read.last() {
            cursor = (*at, last.id);
        }
        let batch: Vec<Expiring> = read.into_iter().map(|(e, _)| e).collect();
        let ids = cleared(db, &batch, pass).await;
        if !ids.is_empty() {
            pass.stats.stragglers +=
                delete_by_ids(db, DELETE_STRAGGLERS_SQL, ids, &["notifications"]).await?[0];
        }
        let elapsed = started.elapsed();
        if !more_to_do(
            rows.len(),
            limits.straggler_batch,
            rows.len(),
            elapsed,
            limits.budget,
        ) {
            return Ok(());
        }
    }
    Ok(())
}

/// What one pass carries from batch to batch: its counts, and the orgs whose
/// store failed or did not answer in time. A held org is not asked again in
/// the same pass, so one stalled store costs the pass [`ORG_STORE_TIMEOUT`]
/// once, not once per batch, and every other org's rows still go.
#[derive(Debug, Default)]
pub(crate) struct Pass {
    pub(crate) stats: SweepStats,
    pub(crate) held: HashSet<Uuid>,
}

/// The most one org's content delete (its connect and its `DELETE`) may take.
/// A store that hangs rather than refusing would otherwise hold the pass, and
/// the replica's claim loop, for as long as it hangs.
pub(crate) const ORG_STORE_TIMEOUT: Duration = Duration::from_secs(10);

/// Delete the content `batch` points at, org by org, and return the ids of
/// the rows whose content is gone (or that had none): the ones that may now
/// be deleted. An org whose store failed keeps its rows for the next pass.
async fn cleared(db: &DatabaseConnection, batch: &[Expiring], pass: &mut Pass) -> Vec<Uuid> {
    cleared_with(batch, pass, ORG_STORE_TIMEOUT, |org_id, ids| async move {
        oxy_oltp::inbox::delete(db, org_id, &ids).await
    })
    .await
}

/// [`cleared`] over `delete`, each call cut at `timeout`.
pub(crate) async fn cleared_with<F, Fut>(
    batch: &[Expiring],
    pass: &mut Pass,
    timeout: Duration,
    delete: F,
) -> Vec<Uuid>
where
    F: Fn(Uuid, Vec<Uuid>) -> Fut,
    Fut: std::future::Future<Output = Result<u64, oxy_oltp::inbox::InboxError>>,
{
    for (org_id, ids) in content_by_org(batch) {
        if pass.held.contains(&org_id) {
            continue;
        }
        let rows = ids.len();
        let error = match tokio::time::timeout(timeout, delete(org_id, ids)).await {
            Ok(Ok(n)) => {
                pass.stats.contents += n;
                continue;
            }
            // No store: no text was ever kept, so there is nothing to wait for.
            Ok(Err(oxy_oltp::inbox::InboxError::NotProvisioned(_))) => continue,
            Ok(Err(e)) => e.to_string(),
            Err(_) => format!("no answer within {}s", timeout.as_secs()),
        };
        tracing::warn!(
            %org_id,
            rows,
            %error,
            "inbox retention could not delete notification content; the org's \
             notifications are kept until the next pass"
        );
        pass.stats.held += 1;
        pass.held.insert(org_id);
    }
    batch
        .iter()
        .filter(|row| !pass.held.contains(&row.org_id))
        .map(|row| row.id)
        .collect()
}

#[cfg(test)]
#[path = "inbox_retention_tests.rs"]
mod tests;
