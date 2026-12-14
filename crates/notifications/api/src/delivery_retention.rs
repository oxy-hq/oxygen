//! Retention for `notification_deliveries`: rows older than the window are
//! deleted, on the custom-app retention loop's tick
//! (`oxy_custom_apps::tracking::spawn_retention_cleanup`, where `oxy-server`
//! hands this in).
//!
//! The table takes a row per (notification, channel) a delivery attempted, up
//! to three per recipient of every send, and until this sweep a row went only
//! when its notification did, which is never: the inbox is kept. It is the
//! largest of the notification ledgers and the only one nothing shows a person.
//!
//! **What reads a row, and for how long.**
//!
//! - The delivery task's claim ([`crate::delivery`]): an insert that finds a row
//!   sends nothing, so a re-run does not send twice, and a `failed` row is
//!   re-claimed. The task retries within minutes; its queue row, the last thing
//!   a re-run could be driven from, is deleted 30 days after it fails.
//! - The quiet-hours summary (`settings::summary`): the pushes held in the last
//!   day.
//! - A person answering "why did this not reach me": the status and reason
//!   code. No route serves it; it is read with SQL.
//!
//! So the default window, 90 days, is three times the longest of them, and a
//! deployment that sets one under 30 accepts that a dead delivery task driven
//! again after its rows went sends again.
//!
//! **What does not go.** The notification itself (`notifications`) and the send
//! (`notification_sends`) are not touched: the first is the inbox a person
//! scrolls back in and the record that a platform notice was already sent, the
//! second holds the idempotency key of the call. Neither has a stated expiry
//! (`internal-docs/custom-app-notifications.md`, "Retention").
//!
//! **What goes is decided by age alone**, on `attempted_at`, which the claim
//! and the outcome both stamp: a row past the window is deleted whatever its
//! `status`. A `claimed` row that old belongs to a task that died mid-send, not
//! to one in flight.
//!
//! **The window** is `OXY_NOTIFICATION_DELIVERY_RETENTION_DAYS`, parsed with
//! the rest of the boot config
//! (`oxy_surface_core::config::notification_delivery_retention`) and handed in
//! by `oxy-server`.
//!
//! **One pass is bounded**, as the invocation sweep it is modelled on
//! (`oxy_custom_apps::invocation_retention`): batches of [`PRUNE_BATCH`], each
//! its own statement and transaction, until a batch comes back short or
//! [`PASS_BUDGET`] is spent. `idx_notification_deliveries_attempted_at` is what
//! makes a batch a short range scan rather than a read of the table.

use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset, Utc};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Statement};

/// Rows one prune statement deletes, so a backlog never holds one long lock.
const PRUNE_BATCH: i64 = 10_000;

/// How long one pass may keep starting batches.
const PASS_BUDGET: Duration = Duration::from_secs(30);

/// `SKIP LOCKED` keeps replicas off each other: two pruning at once claim
/// disjoint rows, and a row a delivery is writing is left for the next batch.
/// No `ORDER BY`: which expired rows go first does not matter, and without one
/// the scan stops at `$2` rows.
const DELETE_BATCH_SQL: &str = "\
DELETE FROM notification_deliveries WHERE ctid IN \
(SELECT ctid FROM notification_deliveries WHERE attempted_at < $1 \
 LIMIT $2 FOR UPDATE SKIP LOCKED)";

/// The instant before which a row is past a `retention_days` window at `now`.
fn cutoff(now: DateTime<Utc>, retention_days: u32) -> DateTime<FixedOffset> {
    (now - chrono::Duration::days(i64::from(retention_days))).fixed_offset()
}

/// Delete delivery rows older than `retention_days`, in batches, until none is
/// left or the pass's time budget is spent. Returns how many went. Idempotent
/// across replicas: two pruning at once delete disjoint rows.
pub async fn prune_expired(db: &DatabaseConnection, retention_days: u32) -> Result<u64, DbErr> {
    // A zero window is every row, the claims of deliveries in flight included.
    // The boot config never yields one, so this is a caller's bug; refuse it
    // rather than empty the table.
    if retention_days == 0 {
        return Err(DbErr::Custom(
            "delivery retention: a 0-day window would delete every delivery".into(),
        ));
    }
    prune_before(
        db,
        cutoff(Utc::now(), retention_days),
        PRUNE_BATCH,
        PASS_BUDGET,
    )
    .await
}

/// Delete rows attempted before `cutoff`, `batch` at a time, until a batch
/// comes back short or `budget` is spent.
async fn prune_before(
    db: &DatabaseConnection,
    cutoff: DateTime<FixedOffset>,
    batch: i64,
    budget: Duration,
) -> Result<u64, DbErr> {
    let started = Instant::now();
    let mut deleted = 0;
    loop {
        let statement = Statement::from_sql_and_values(
            db.get_database_backend(),
            DELETE_BATCH_SQL,
            [cutoff.into(), batch.into()],
        );
        let rows = db.execute_raw(statement).await?.rows_affected();
        deleted += rows;
        if rows < batch as u64 {
            return Ok(deleted);
        }
        if started.elapsed() >= budget {
            tracing::info!(
                deleted,
                "delivery retention: the pass stopped on its time budget with more to delete; \
                 the next pass continues"
            );
            return Ok(deleted);
        }
    }
}

#[cfg(test)]
#[path = "delivery_retention_tests.rs"]
mod tests;
