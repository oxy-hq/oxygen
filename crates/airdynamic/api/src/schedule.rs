//! Score schedules: a global tick that keeps `airdynamic_schedules` in step with the compiled
//! definitions and fires the due rows.
//!
//! **Reconcile.** Each workspace's promoted revision decides which worlds are scheduled: a
//! world with a `schedule` and no row (or a row of another revision) is upserted with its next
//! occurrence; a row whose world is gone from that revision, or lost its schedule, is deleted.
//! Nothing here parses a world's `source`: the compile lifted `schedule` and `timezone`.
//!
//! **Fire.** A due row is advanced by compare-and-set on the `next_run_at` it was read at, and
//! only the replica that won the advance enqueues, so two pods ticking at once enqueue one
//! task. If that enqueue fails, the winner moves the row 5 minutes on, so the slot is retried
//! rather than lost, without re-firing every tick. A run
//! queued for a world a later promotion dropped fails `NotCompiled` and retries
//! within its policy; the next tick deletes the row.

use crate::score_task::{ScorePayload, enqueue_score};
use agentic_runtime::cron::next_occurrence_after;
use chrono::{DateTime, Utc};
use oxy_surface_core::seams::TickDeps;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, FromQueryResult, Statement};
use uuid::Uuid;

/// Due rows one tick fires; the rest wait for the next pass.
const FIRE_LIMIT: i64 = 50;

/// How long after a failed enqueue the row is tried again.
const RETRY_AFTER: chrono::Duration = chrono::Duration::minutes(5);

/// One pass at `now`: reconcile, then fire. How many score runs it enqueued.
pub async fn tick(deps: &TickDeps<'_>, now: DateTime<Utc>) -> usize {
    if let Err(e) = reconcile(deps.db, now).await {
        tracing::warn!(error = %e, "airdynamic schedule reconcile failed");
    }
    match fire(deps, now).await {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!(error = %e, "airdynamic schedule fire failed");
            0
        }
    }
}

#[derive(Debug, FromQueryResult)]
struct Wanted {
    workspace_id: Uuid,
    world: String,
    revision_id: Uuid,
    schedule: String,
    timezone: String,
}

async fn reconcile(db: &DatabaseConnection, now: DateTime<Utc>) -> Result<(), sea_orm::DbErr> {
    db.execute_raw(Statement::from_string(
        DbBackend::Postgres,
        "DELETE FROM airdynamic_schedules s WHERE NOT EXISTS ( \
           SELECT 1 FROM airdynamic_definitions d \
           JOIN workspaces w ON w.id = d.workspace_id AND w.current_revision_id = d.revision_id \
           WHERE d.workspace_id = s.workspace_id AND d.world = s.world \
             AND d.schedule IS NOT NULL)",
    ))
    .await?;
    let wanted = Wanted::find_by_statement(Statement::from_string(
        DbBackend::Postgres,
        "SELECT d.workspace_id, d.world, d.revision_id, d.schedule AS schedule, \
                COALESCE(d.timezone, 'UTC') AS timezone \
         FROM airdynamic_definitions d \
         JOIN workspaces w ON w.id = d.workspace_id AND w.current_revision_id = d.revision_id \
         LEFT JOIN airdynamic_schedules s \
           ON s.workspace_id = d.workspace_id AND s.world = d.world \
         WHERE d.schedule IS NOT NULL AND (s.world IS NULL OR s.revision_id <> d.revision_id)",
    ))
    .all(db)
    .await?;
    for w in wanted {
        if let Err(e) = upsert(db, &w, now).await {
            tracing::warn!(world = %w.world, error = %e, "airdynamic schedule not reconciled");
        }
    }
    Ok(())
}

async fn upsert(db: &DatabaseConnection, w: &Wanted, now: DateTime<Utc>) -> Result<(), String> {
    let next = next_occurrence_after(&w.schedule, &w.timezone, now)?;
    // A promotion that keeps the schedule keeps its slot, so a due row still fires.
    // The revision guard keeps a slower replica from resetting a row another one already
    // reconciled and fired.
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "INSERT INTO airdynamic_schedules \
           (workspace_id, world, revision_id, cron, timezone, next_run_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) \
         ON CONFLICT (workspace_id, world) DO UPDATE SET \
           revision_id = EXCLUDED.revision_id, cron = EXCLUDED.cron, \
           timezone = EXCLUDED.timezone, \
           next_run_at = CASE WHEN airdynamic_schedules.cron = EXCLUDED.cron \
             AND airdynamic_schedules.timezone = EXCLUDED.timezone \
             THEN airdynamic_schedules.next_run_at ELSE EXCLUDED.next_run_at END, \
           last_error = NULL, updated_at = EXCLUDED.updated_at \
         WHERE airdynamic_schedules.revision_id <> EXCLUDED.revision_id",
        [
            w.workspace_id.into(),
            w.world.clone().into(),
            w.revision_id.into(),
            w.schedule.clone().into(),
            w.timezone.clone().into(),
            next.into(),
            now.into(),
        ],
    ))
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[derive(Debug, FromQueryResult)]
struct Due {
    workspace_id: Uuid,
    world: String,
    cron: String,
    timezone: String,
    next_run_at: DateTime<Utc>,
}

async fn fire(deps: &TickDeps<'_>, now: DateTime<Utc>) -> Result<usize, sea_orm::DbErr> {
    let due = Due::find_by_statement(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT workspace_id, world, cron, timezone, next_run_at FROM airdynamic_schedules \
         WHERE next_run_at <= $1 ORDER BY next_run_at LIMIT $2",
        [now.into(), FIRE_LIMIT.into()],
    ))
    .all(deps.db)
    .await?;
    let mut fired = 0;
    for row in due {
        match fire_one(deps, &row, now).await {
            Ok(true) => fired += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!(world = %row.world, error = %e, "airdynamic schedule row"),
        }
    }
    Ok(fired)
}

/// Whether this replica won the row and enqueued its run. An enqueue failure is retried
/// [`RETRY_AFTER`] later (the day's slot is kept) and is recorded in `last_error`.
async fn fire_one(
    deps: &TickDeps<'_>,
    row: &Due,
    now: DateTime<Utc>,
) -> Result<bool, sea_orm::DbErr> {
    let next = match next_occurrence_after(&row.cron, &row.timezone, now) {
        Ok(next) => next,
        Err(e) => {
            // Push the slot out so a bad row does not occupy a fire slot every tick.
            defer(deps.db, row, &format!("schedule: {e}"), now).await?;
            return Ok(false);
        }
    };
    let won = deps
        .db
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "UPDATE airdynamic_schedules SET next_run_at = $1, updated_at = $2 \
             WHERE workspace_id = $3 AND world = $4 AND next_run_at = $5",
            [
                next.into(),
                now.into(),
                row.workspace_id.into(),
                row.world.clone().into(),
                row.next_run_at.into(),
            ],
        ))
        .await?
        .rows_affected()
        == 1;
    if !won {
        return Ok(false);
    }
    let payload = ScorePayload {
        workspace_id: row.workspace_id,
        world: row.world.clone(),
        force_from: None,
    };
    match enqueue_score(deps.db, deps.task_queue.as_ref(), &payload).await {
        Ok(_) => {
            clear_error(deps.db, row).await?;
            Ok(true)
        }
        Err(e) => {
            retry_soon(deps.db, row, (next, now), &e).await?;
            Ok(false)
        }
    }
}

/// An enqueue failed after this replica advanced the row to `next`: move it to [`RETRY_AFTER`]
/// past `now` (or `next`, if that comes first), so a daily cron does not lose its day, the row
/// does not re-fire every tick, and a failing row does not sit at the head of the
/// [`FIRE_LIMIT`] window; and record why. Guarded on `next`, so a row another writer moved
/// since is left alone (only the error is recorded).
async fn retry_soon(
    db: &DatabaseConnection,
    row: &Due,
    (next, now): (DateTime<Utc>, DateTime<Utc>),
    error: &str,
) -> Result<(), sea_orm::DbErr> {
    let retry = (now + RETRY_AFTER).min(next);
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "UPDATE airdynamic_schedules SET last_error = $1, \
         next_run_at = CASE WHEN next_run_at = $2 THEN $3 ELSE next_run_at END \
         WHERE workspace_id = $4 AND world = $5",
        [
            error.into(),
            next.into(),
            retry.into(),
            row.workspace_id.into(),
            row.world.clone().into(),
        ],
    ))
    .await
    .map(|_| ())
}

/// An unreadable schedule: record why and look again in an hour.
async fn defer(
    db: &DatabaseConnection,
    row: &Due,
    error: &str,
    now: DateTime<Utc>,
) -> Result<(), sea_orm::DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "UPDATE airdynamic_schedules SET last_error = $1, next_run_at = $2 \
         WHERE workspace_id = $3 AND world = $4 AND next_run_at = $5",
        [
            error.into(),
            (now + chrono::Duration::hours(1)).into(),
            row.workspace_id.into(),
            row.world.clone().into(),
            row.next_run_at.into(),
        ],
    ))
    .await
    .map(|_| ())
}

async fn clear_error(db: &DatabaseConnection, row: &Due) -> Result<(), sea_orm::DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "UPDATE airdynamic_schedules SET last_error = NULL \
         WHERE workspace_id = $1 AND world = $2 AND last_error IS NOT NULL",
        [row.workspace_id.into(), row.world.clone().into()],
    ))
    .await
    .map(|_| ())
}
