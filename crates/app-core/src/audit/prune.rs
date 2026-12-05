//! Retention for the audit log: the bounded sweep and the daily loop that drives
//! it. Per-token usage has its own daily loop in `oxy-server`
//! (`drivers::token_usage_flush`) since #5063.
//!
//! Split out of `audit.rs` (which is at its size limit) rather than grown there.

use std::time::Duration;

use chrono::Utc;
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement, TransactionTrait,
};
use uuid::Uuid;

/// How long the audit log is retained. It's write-heavy, so we keep a rolling
/// window rather than growing unbounded; verification (`super::verify_chain`) is
/// anchored so a prune doesn't report a false break.
pub const AUDIT_RETENTION_DAYS: i64 = 30;

/// Rows one prune statement deletes. The append-only trigger is `FOR EACH ROW`,
/// so every row deleted runs a plpgsql call, and the batch holds its row locks
/// and writes its WAL for as long as the statement runs. A few thousand keeps one
/// statement short while still draining a day of events in a handful of batches.
const PRUNE_BATCH: u64 = 5_000;

/// Most batches one pass runs, so a backlog can never turn the sweep into an
/// hours-long delete: 1M rows a pass at [`PRUNE_BATCH`]. The next pass continues
/// where this one stopped — the cutoff only ever moves forward.
const PRUNE_MAX_BATCHES: u32 = 200;

/// Breath between batches, so the sweep yields the table to live writers instead
/// of holding a hot loop against it. At the cap that is 40s of pausing in a pass,
/// which a daily sweep can afford.
const PRUNE_BATCH_PAUSE: Duration = Duration::from_millis(200);

/// The transaction-scoped Postgres setting that lets the retention prune
/// delete. Checked by the `audit_events_append_only` trigger.
pub const PRUNE_SETTING: &str = "oxy.audit_prune";

/// Delete audit events older than `retain_days`, returning how many rows went. The
/// chain stays verifiable over the retained window (see `super::verify_chain`).
/// Idempotent and cheap to run often — it only ever touches rows past the cutoff.
///
/// **Bounded: batches of [`PRUNE_BATCH`], each its own transaction, up to
/// [`PRUNE_MAX_BATCHES`] a call.** One unbounded `DELETE` is correct and
/// occasionally brutal — the first sweep over a grown table, or any backlog, takes
/// a row lock on everything past the cutoff and writes the lot as one WAL burst
/// while live writers queue behind it. Every replica runs this same sweep, so they
/// would each sit on the others' locks for that whole time rather than finding the
/// work already done. Batching shortens the locks and makes the sweep
/// interruptible; the row set it converges on is the same either way.
///
/// Oldest first, so every org's retained rows stay a *suffix* of its chain at each
/// intermediate step and `verify_chain` keeps an anchor to trust. The ordering is
/// by `created_at` (served by `idx_audit_events_created_at`), which agrees with
/// `seq` order except within the clock skew between replicas — and these rows are
/// `retain_days` old, so that window is nowhere near the cutoff.
pub async fn prune_older_than(db: &DatabaseConnection, retain_days: i64) -> Result<u64, DbErr> {
    prune_older_than_in_batches(db, retain_days, PRUNE_BATCH, PRUNE_MAX_BATCHES).await
}

/// [`prune_older_than`] with its two bounds spelled out: `batch` rows a
/// transaction, `max_batches` transactions before the pass gives up and leaves
/// the rest to the next one. Exposed so a test can drive both bounds with a
/// handful of rows instead of a million.
pub async fn prune_older_than_in_batches(
    db: &DatabaseConnection,
    retain_days: i64,
    batch: u64,
    max_batches: u32,
) -> Result<u64, DbErr> {
    let cutoff = (Utc::now() - chrono::Duration::days(retain_days)).fixed_offset();
    let mut total = 0u64;
    for pass in 0..max_batches {
        let deleted = prune_batch(db, cutoff, batch).await?;
        total += deleted;
        // A short batch means nothing is left past the cutoff.
        if deleted < batch {
            return Ok(total);
        }
        if pass + 1 < max_batches {
            tokio::time::sleep(PRUNE_BATCH_PAUSE).await;
        }
    }
    tracing::info!(
        pruned = total,
        max_batches,
        "audit prune: per-pass cap reached; the next pass continues from here"
    );
    Ok(total)
}

/// One bounded delete, in its own transaction. Returns the rows it took.
async fn prune_batch(
    db: &DatabaseConnection,
    cutoff: chrono::DateTime<chrono::FixedOffset>,
    batch: u64,
) -> Result<u64, DbErr> {
    // The table is append-only at the database (a `BEFORE UPDATE OR DELETE`
    // trigger); DELETE is opened for this transaction alone by the flag the
    // trigger checks. `SET LOCAL` dies with the transaction, so nothing else on
    // the connection inherits it — which is why the flag is set per batch rather
    // than once for the sweep.
    let txn = db.begin().await?;
    let backend = txn.get_database_backend();
    if backend == DatabaseBackend::Postgres {
        txn.execute_unprepared(&format!("SET LOCAL {PRUNE_SETTING} = 'on'"))
            .await?;
    }
    // `delete_many()` takes no LIMIT, so the bound goes in a subquery. Deleting by
    // the primary key keeps the planner on the `created_at` index for the choosing
    // and off a second scan for the deleting.
    let res = txn
        .execute_raw(Statement::from_sql_and_values(
            backend,
            "DELETE FROM audit_events WHERE id IN (\
                 SELECT id FROM audit_events WHERE created_at < $1 \
                 ORDER BY created_at LIMIT $2\
             )",
            [cutoff.into(), (batch as i64).into()],
        ))
        .await?;
    txn.commit().await?;
    Ok(res.rows_affected())
}

/// How often the sweep runs. Not configurable: the window is 30 days, so the
/// cadence only has to be well under it, and an `OXY_*` read here would have to
/// go through `oxy_surface_core::config::BootConfig` (the `env_reads` guard), which
/// is more surface than a daily sweep needs.
const PRUNE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// The window a process's first pass is scattered across.
///
/// Every replica boots within a few seconds of its neighbours during a rollout,
/// so an immediate first pass puts the whole fleet into the same sweep at once.
/// Fifteen minutes is enough to spread them and short enough that any process
/// alive long enough to matter still prunes: this repo redeploys several times a
/// day, so a loop that waited a full interval to start would, on a fleet like
/// that, never sweep at all.
const PRUNE_STARTUP_WINDOW: Duration = Duration::from_secs(15 * 60);

/// Spawn a detached **daily** loop that prunes audit events past
/// [`AUDIT_RETENTION_DAYS`]. The prune is idempotent and batched
/// ([`prune_older_than`]), so running it on every replica is harmless; the daily
/// cadence keeps the sweep negligible. Spawned alongside the other pure-DB
/// maintenance loops, regardless of `--no-workers`.
///
/// The first pass is jittered, not skipped ([`PRUNE_STARTUP_WINDOW`]).
///
/// `platform` is the platform database port each pass connects through (the
/// host's `ProcessPlatformDb`, whose connect is the process pool; domain S2-d).
pub fn spawn_audit_prune_loop(platform: crate::app_state::PlatformDatabase) {
    tokio::spawn(async move {
        tokio::time::sleep(startup_delay(PRUNE_STARTUP_WINDOW)).await;
        prune_pass(&*platform).await;

        let mut tick = tokio::time::interval(PRUNE_INTERVAL);
        // A pass skipped because the last one ran long is a pass whose work the
        // next one picks up anyway; don't queue them.
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.tick().await; // `interval` fires one at once; the pass above was it.
        loop {
            tick.tick().await;
            prune_pass(&*platform).await;
        }
    });
}

/// A delay drawn uniformly from `0..window`, so two replicas starting together
/// sweep at different times.
///
/// The entropy is a v4 uuid rather than `rand`, which this crate does not
/// depend on and which one jitter draw does not justify adding: app-core sits
/// under every surface, so a dependency here rebuilds all of them.
fn startup_delay(window: Duration) -> Duration {
    let secs = window.as_secs();
    if secs == 0 {
        return Duration::ZERO;
    }
    Duration::from_secs((Uuid::new_v4().as_u128() as u64) % secs)
}

/// One sweep over the audit window.
async fn prune_pass(
    platform: &dyn entity::platform_db::PlatformDb<Error = oxy_shared::errors::OxyError>,
) {
    match entity::platform_db::PlatformDb::connect(platform).await {
        Ok(db) => match prune_older_than(&db, AUDIT_RETENTION_DAYS).await {
            Ok(n) if n > 0 => tracing::info!(
                pruned = n,
                retain_days = AUDIT_RETENTION_DAYS,
                "audit prune"
            ),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "audit prune failed"),
        },
        Err(e) => tracing::warn!(error = %e, "audit prune: DB connect failed; skipping"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window is the whole point: a zero delay is the startup storm back, and
    /// a delay at or past the interval is the bug this replaced (a fleet that
    /// redeploys daily would never reach its first pass).
    #[test]
    fn the_startup_delay_lands_inside_its_window_and_moves() {
        let window = PRUNE_STARTUP_WINDOW;
        let draws: Vec<Duration> = (0..32).map(|_| startup_delay(window)).collect();
        for d in &draws {
            assert!(*d < window, "{d:?} is outside {window:?}");
        }
        assert!(
            draws.iter().collect::<std::collections::HashSet<_>>().len() > 1,
            "every replica would sweep at the same second: {draws:?}"
        );
        assert!(
            window < PRUNE_INTERVAL,
            "a startup delay past the interval is a loop that may never run a pass"
        );
    }

    #[test]
    fn a_zero_window_is_no_delay_rather_than_a_division_by_zero() {
        assert_eq!(startup_delay(Duration::ZERO), Duration::ZERO);
    }
}
