//! The reaper's pass over the durable queue: stale claims back to `queued`,
//! exhausted ones to `dead`, and the counters the metrics endpoint reads.

use std::sync::atomic::{AtomicU64, Ordering};

use sea_orm::{DatabaseConnection, DbErr};

/// A task this reaper cycle moved to `dead`, captured **as it was while still
/// claimed** — the dying worker's id is the whole point, and dead-lettering
/// nulls `worker_id` out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadTask {
    pub task_id: String,
    pub run_id: String,
    /// The worker that held the claim when it was reaped. `None` only for a
    /// row that was somehow `claimed` with no owner — itself worth seeing.
    pub worker_id: Option<String>,
}

/// What a reaper cycle did. Kept split because a requeue is routine churn
/// while a dead-letter is data leaving the pipeline — conflating them (as the
/// previous `u64` return did) made the dead-letter rate invisible in logs and
/// metrics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReapOutcome {
    /// Stale claims returned to `queued` for another worker to pick up.
    pub requeued: u64,
    /// Claims that exhausted `max_claims` and were moved to `dead`.
    pub dead_lettered: u64,
    /// Identity of each row moved to `dead` this cycle.
    ///
    /// Production reads this only inside [`reap_stale_tasks`], which emits the
    /// per-row `warn!` before returning; no caller consumes it today. It is
    /// carried on the outcome anyway because it is the **only** assertion
    /// surface for that log line — the worker id appears nowhere else, and
    /// without it a regression that silently logs `worker_id = <none>` (which
    /// is exactly what the first cut of this code shipped) is invisible to
    /// every test. Requeues deliberately stay aggregate: they are routine and
    /// would flood a 30s loop.
    pub dead_tasks: Vec<DeadTask>,
}

impl ReapOutcome {
    /// Rows touched in total. Use only for "did anything happen" checks —
    /// prefer the split fields for logging and metrics.
    pub fn total(&self) -> u64 {
        self.requeued + self.dead_lettered
    }
}

/// Monotonic reap-event counters, read by `oxy-app`'s metrics endpoint
/// (`/metrics`, `oxy worker --health-port`).
///
/// Incremented inside [`reap_stale_tasks`] itself, not by any one caller.
/// This function is the single choke point every reap path funnels
/// through: the periodic `background::run_reaper_cycle` loop,
/// and — via `DurableTransport::run_reaper` — the `oxy worker` startup
/// pre-pass, the admin `/run-reaper` handler, and pipeline recovery.
/// Counting one call further up the stack (as a previous version of this
/// code did, in `run_reaper_cycle`) silently missed the other three;
/// counting here is correct by construction for all of them.
///
/// They live in `crud` rather than `background` on purpose: `background`
/// already depends on `crud` (it calls [`reap_stale_tasks`]), and a static
/// referenced from both directions would invert that — `crud` is the lower
/// layer, so the statics belong here and `background` (and everyone else)
/// reads them from this module.
pub static TASKS_REQUEUED: AtomicU64 = AtomicU64::new(0);
/// See [`TASKS_REQUEUED`] — same rationale, counts dead-letters instead of
/// requeues.
pub static TASKS_DEAD_LETTERED: AtomicU64 = AtomicU64::new(0);

/// Reap stale claimed tasks whose heartbeat has expired past their
/// visibility timeout. Tasks that have exceeded `max_claims` are
/// dead-lettered instead of re-queued; each dead letter ends its run through
/// `ports`, whose observers are told of each root run it fails.
///
/// A claim's silence counts from when the database last came back from an
/// outage ([`super::availability`]): one that went silent because nobody
/// could write a heartbeat is not a dead worker's.
pub async fn reap_stale_tasks(
    db: &DatabaseConnection,
    ports: &super::dead_letter::DeadLetterPorts,
) -> Result<ReapOutcome, DbErr> {
    use sea_orm::{ConnectionTrait, DatabaseBackend, FromQueryResult, Statement, TransactionTrait};

    // Silence is evidence of a dead worker only while the database was there
    // to hear a beat. While this process cannot reach it nothing is reaped,
    // and a claim's silence counts from when the database last came back
    // (`since`, in both statements): see `super::availability`. The plain
    // `last_heartbeat` predicate stays beside it, for `idx_task_queue_reap`.
    if super::availability::locally_unreachable() {
        return Ok(ReapOutcome::default());
    }
    let since = super::availability::available_since_sql();

    // Both statements run in one transaction so a failure of either leaves
    // *neither* applied. Without it, a dead-letter UPDATE that autocommits
    // followed by a failing requeue returns `Err` before `ReapOutcome` is
    // built, so the caller's `Err` arm never increments
    // `oxy_tasks_dead_lettered_total` — and those rows are now `'dead'`, so
    // no later cycle re-matches `queue_status = 'claimed'` to count them.
    // The batch would be permanently missing from the metric. Atomicity means
    // the retry on the next tick re-does and re-counts the whole cycle.
    let txn = db.begin().await?;

    // Dead-letter tasks that have been claimed too many times.
    //
    // The identity of the dying row is captured in a CTE *before* the update
    // rather than by a plain `RETURNING`, because Postgres `RETURNING`
    // reflects the row's **post-update** state: with `SET worker_id = NULL`
    // in the same statement, `RETURNING worker_id` yields NULL, silently
    // reducing the whole point of this log line to `worker_id = <none>`.
    // The `FOR UPDATE` both locks the doomed rows for the update that follows
    // and forces the CTE to materialize; it also re-checks the predicate
    // against the latest row version, so a task whose worker heartbeats
    // concurrently drops out of the batch instead of being wrongly reaped.
    #[derive(FromQueryResult)]
    struct DeadRow {
        task_id: String,
        run_id: String,
        worker_id: Option<String>,
        claim_count: i32,
    }

    let dead_rows = DeadRow::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        format!(
            "WITH dying AS ( \
                 SELECT task_id, run_id, worker_id, claim_count \
                 FROM agentic_task_queue \
                 WHERE queue_status = 'claimed' \
                   AND claim_count >= max_claims \
                   AND last_heartbeat < now() - (visibility_timeout_secs || ' seconds')::interval \
                   AND {since} < now() - (visibility_timeout_secs || ' seconds')::interval \
                 FOR UPDATE \
             ) \
             UPDATE agentic_task_queue q \
             SET queue_status = 'dead', worker_id = NULL, claimed_at = NULL, updated_at = now() \
             FROM dying d \
             WHERE q.task_id = d.task_id \
             RETURNING d.task_id, d.run_id, d.worker_id, d.claim_count"
        ),
    ))
    .all(&txn)
    .await?;

    // Re-queue tasks that are still under max_claims. `last_heartbeat` is
    // nulled to match `requeue_task` / `reset_task_to_queued` / the admin
    // `reenqueue_dead` path — otherwise the row sits `queued` carrying its
    // dead owner's expired heartbeat and "how long has this been queued"
    // is unanswerable from the row.
    let requeued = txn
        .execute_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            format!(
                "UPDATE agentic_task_queue \
                 SET queue_status = 'queued', worker_id = NULL, claimed_at = NULL, \
                     last_heartbeat = NULL, updated_at = now() \
                 WHERE queue_status = 'claimed' \
                   AND claim_count < max_claims \
                   AND last_heartbeat < now() - (visibility_timeout_secs || ' seconds')::interval \
                   AND {since} < now() - (visibility_timeout_secs || ' seconds')::interval"
            ),
        ))
        .await?;

    txn.commit().await?;

    // Bump the counters here, after the commit — never before it and never
    // in the caller. After it: a cycle whose transaction rolled back (the
    // `?` above already returned `Err`) must not be counted, since the next
    // tick will re-do and re-count the whole cycle. In this function, not
    // the caller: see [`TASKS_REQUEUED`] for why counting here is what
    // makes all four production reap call sites observed, not just one.
    TASKS_REQUEUED.fetch_add(requeued.rows_affected(), Ordering::Relaxed);
    TASKS_DEAD_LETTERED.fetch_add(dead_rows.len() as u64, Ordering::Relaxed);

    // Logged only after the commit: a dead-letter that rolled back is not a
    // dead-letter, and an operator chasing these must not be sent after rows
    // that are still queued.
    // The run of each dead row, after the commit for the same reason as the
    // log: a dead-letter that rolled back must not end anyone's run.
    for r in &dead_rows {
        super::dead_letter::end_reaped_run(db, &r.task_id, r.claim_count, ports).await;
    }

    let dead_tasks: Vec<DeadTask> = dead_rows
        .into_iter()
        .map(|r| DeadTask {
            task_id: r.task_id,
            run_id: r.run_id,
            worker_id: r.worker_id,
        })
        .collect();

    for t in &dead_tasks {
        tracing::warn!(
            target: "background",
            task_id = %t.task_id,
            run_id = %t.run_id,
            worker_id = t.worker_id.as_deref().unwrap_or("<none>"),
            "dead-lettered: task exhausted max_claims"
        );
    }

    Ok(ReapOutcome {
        requeued: requeued.rows_affected(),
        dead_lettered: dead_tasks.len() as u64,
        dead_tasks,
    })
}
