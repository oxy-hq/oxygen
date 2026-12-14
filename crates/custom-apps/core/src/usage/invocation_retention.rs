//! Retention for `app_function_invocations`: rows older than the window are
//! deleted by the tracking cleanup loop (`tracking::spawn_retention_cleanup`).
//!
//! The table takes a row per Oxy Function invocation, with the response body
//! of every keyed (idempotent) call, and until this sweep the only thing that
//! deleted one was the cascade from its build being garbage-collected. An app
//! whose production build stays put therefore kept every invocation it ever
//! made. The readers take a recent window: the weekly usage report two weeks,
//! the console's lists and the failure feed a month at most.
//!
//! **The longest reader sets the default.** `platform_facts` counts function
//! calls per week for up to `MAX_WEEKS` (26, so 182 days) and looks back
//! `LAST_ACTIVITY_HORIZON_DAYS` (180) for an org's last activity. The default
//! window, 200 days, clears both. A deployment that sets a shorter one gets
//! what it asked for: weeks older than the window count no calls, and a
//! customer whose only activity past it was a function call reads as inactive.
//!
//! **The window** is `OXY_APP_INVOCATION_RETENTION_DAYS`, 200 by default. This
//! crate does not read it: it is parsed with the rest of the boot config
//! (`oxy_surface_core::config::app_invocation_retention`) and handed in by
//! `oxy-server`, the way the guard on `OXY_*` reads asks.
//!
//! **What goes is decided by age alone.** A row past the window is deleted
//! whatever its `status`: no invocation runs for days, so a `running` row that
//! old is one whose settle was lost, not one still in flight. A row inside the
//! window is never touched, `running` or not, so the sweep cannot race a live
//! invocation.
//!
//! **What goes with it.** An idempotency key is the row: once the row is
//! deleted the key no longer deduplicates, and a retry that late runs the
//! function again. `app_function_invocation_calls` is the one foreign key onto
//! this table and it cascades (its own prune is days, so there is rarely
//! anything left to cascade to). Every other `invocation_id` column
//! (`parent_invocation_id` here, the app-events tables) is a plain pointer
//! with no constraint, and dangles harmlessly.
//!
//! **One pass is bounded.** It deletes in batches of [`PRUNE_BATCH`], each its
//! own statement and its own transaction, and stops after [`PASS_BUDGET`]: the
//! first pass on a deployment that never pruned has a backlog, and a pass that
//! drained all of it would load the database for minutes. What is left is the
//! next pass's. `idx_app_function_invocations_created_at` is what makes a
//! batch a short range scan rather than a read of the table.

use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset, Utc};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Statement};

/// Rows one prune statement deletes, so a large backlog never holds one long
/// lock. Smaller than the call-trace prune's: these rows carry a stored
/// response body and four more indexes.
const PRUNE_BATCH: i64 = 5_000;

/// How long one pass may keep starting batches.
const PASS_BUDGET: Duration = Duration::from_secs(30);

/// `SKIP LOCKED` is what keeps replicas off each other: two pruning at once
/// claim disjoint rows instead of one waiting on the other's locks, and a row
/// a writer holds is left for the next batch. No `ORDER BY`: which expired rows
/// go first does not matter, and without one the scan stops at `$2` rows.
const DELETE_BATCH_SQL: &str = "\
DELETE FROM app_function_invocations WHERE ctid IN \
(SELECT ctid FROM app_function_invocations WHERE created_at < $1 \
 LIMIT $2 FOR UPDATE SKIP LOCKED)";

/// The instant before which a row is past a `retention_days` window at `now`.
fn cutoff(now: DateTime<Utc>, retention_days: u32) -> DateTime<FixedOffset> {
    (now - chrono::Duration::days(i64::from(retention_days))).fixed_offset()
}

/// Delete invocation rows older than `retention_days`, in batches, until none
/// is left or the pass's time budget is spent. Returns how many went.
/// Idempotent across replicas: two pruning at once delete disjoint rows.
pub async fn prune_expired(db: &DatabaseConnection, retention_days: u32) -> Result<u64, DbErr> {
    // A zero window is every row, live invocations included. The boot config
    // never yields one, so this is a caller's bug; refuse it rather than
    // empty the table.
    if retention_days == 0 {
        return Err(DbErr::Custom(
            "invocation retention: a 0-day window would delete every invocation".into(),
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

/// Delete rows created before `cutoff`, `batch` at a time, until a batch comes
/// back short or `budget` is spent.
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
                "invocation retention: the pass stopped on its time budget with more to delete; \
                 the next pass continues"
            );
            return Ok(deleted);
        }
    }
}

#[cfg(test)]
#[path = "invocation_retention_tests.rs"]
mod tests;
