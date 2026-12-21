//! The row an enqueue writes, shared by [`super::queue::enqueue_task`]'s
//! upsert and the keyed enqueue here: a task that holds a dedupe key, at most
//! one live task per key (gap G10). A keyed and an unkeyed enqueue write the
//! same row but for the key.

use agentic_core::task_queue::NewTask;
use sea_orm::{ActiveValue::*, ConnectionTrait, DatabaseBackend, DbErr, EntityTrait, Statement};

use super::now;
use crate::entity::task_queue;

/// What re-enqueueing an existing `task_id` rewrites: the row becomes fresh
/// queued work. Not the key: an unkeyed re-enqueue keeps the row's.
pub(super) const REENQUEUE_COLUMNS: [task_queue::Column; 11] = [
    task_queue::Column::QueueStatus,
    task_queue::Column::Spec,
    task_queue::Column::Policy,
    task_queue::Column::WorkerId,
    task_queue::Column::LastHeartbeat,
    task_queue::Column::ClaimedAt,
    task_queue::Column::ClaimCount,
    // Clears any prior deferral — see `available_at` in `queued_row`.
    task_queue::Column::AvailableAt,
    task_queue::Column::FirstDeferredAt,
    task_queue::Column::RetryAttempt,
    task_queue::Column::UpdatedAt,
];

/// The row an enqueue writes: `queued`, claimable at `task.available_at`
/// (`now` when `None`), a first attempt, no key. Shared by the upsert in
/// [`super::queue::enqueue_task`] and the keyed insert ([`enqueue_task_once`]),
/// so the two cannot drift.
pub(super) fn queued_row(
    task: &NewTask<'_>,
    now: sea_orm::prelude::DateTimeWithTimeZone,
) -> task_queue::ActiveModel {
    let NewTask {
        task_id,
        run_id,
        parent_task_id,
        spec,
        policy,
        scope,
        available_at,
    } = *task;
    let available_at = available_at.unwrap_or(now);
    task_queue::ActiveModel {
        task_id: Set(task_id.to_string()),
        run_id: Set(run_id.to_string()),
        parent_task_id: Set(parent_task_id.map(String::from)),
        // The trigger derives it; see `task_queue::Model::root_task_id`.
        root_task_id: NotSet,
        queue_status: Set("queued".to_string()),
        spec: Set(serde_json::to_value(spec).unwrap()),
        policy: Set(policy.map(|p| serde_json::to_value(p).unwrap())),
        worker_id: Set(None),
        last_heartbeat: Set(None),
        claimed_at: Set(None),
        visibility_timeout_secs: Set(60),
        claim_count: Set(0),
        claim_epoch: Set(0),
        max_claims: Set(3),
        scope_owned: Set(scope.is_owned()),
        // Explicitly `now()`, not `NotSet`. An enqueue MEANS "claimable now",
        // and saying so is what makes the upsert in `enqueue_task_inner` correct: this row is
        // also the conflict path for re-enqueueing an existing `task_id`
        // (retry, reset). Leaving the column unwritten there would inherit a
        // prior `defer_task` deadline, so an explicit re-enqueue would sit
        // invisible for the remainder of a deferral its caller never chose.
        //
        // **This timestamp comes from the APP's clock, and the predicate that
        // reads it (`available_at <= now()` in `claim_task_under_root`)
        // evaluates on the DATABASE's.** They are different machines in any
        // real deployment. If the database runs behind the app by more than
        // the enqueue→claim gap — milliseconds — a freshly enqueued row is
        // briefly invisible to a claim.
        //
        // Deliberately left as-is — but cost it honestly, because this comment
        // is what someone will re-decide from. The skew *window* is
        // sub-second; the *latency* is up to one poll interval, 10s by
        // default. A missed claim returns `Ok(None)` from `recv_assignment`,
        // which parks on `new_task_notify` / `router.wait_for_task` — and this
        // enqueue's NOTIFY was already consumed by the poll that missed it, so
        // absent unrelated traffic the next wake is `DEFAULT_POLL_INTERVAL`.
        //
        // Still latency rather than lost work, which is what keeps it out of
        // scope: a server-side `now()` would mean hand-writing this upsert
        // (SeaORM's `ActiveModel` cannot express it) and re-deriving the
        // conflict semantics above. It is written down because it is invisible
        // in the code and reads as a logic bug when it bites — the claim just
        // returns `None`, and in tests that surfaces as an unrelated assertion
        // failing several steps later.
        //
        // `created_at` below is stamped from the same clock and is
        // `claim_task_under_root`'s `ORDER BY` key, so multi-instance skew also perturbs
        // claim *order*. Fairness rather than correctness, and equally
        // invisible.
        available_at: Set(available_at),
        // Fresh work is not waiting on anything — clear any prior streak, on
        // the upsert path too (same reasoning as `available_at`).
        first_deferred_at: Set(None),
        // A fresh enqueue is a first attempt, on the upsert path too.
        retry_attempt: Set(0),
        // Unwritten, so an enqueue is the statement it was before the column
        // existed (a migration test seeds an older schema through it).
        // `last_error` is the error of the row's last failed attempt: readers
        // select it only while `retry_attempt > 0`, which the line above
        // resets, or the row is `failed`, and a failure that records no error
        // clears one left by an earlier life (`FORGET_EARLIER_ERROR`).
        last_error: NotSet,
        // Unwritten: an unkeyed insert leaves it NULL, and the upsert above
        // keeps whatever the row had (it is not in `update_columns`).
        dedupe_key: NotSet,
        created_at: Set(now),
        updated_at: Set(now),
    }
}

/// The live task holding a dedupe key. The predicate spells
/// `idx_task_queue_dedupe_key_live`'s (runtime migration
/// `AddTaskQueueDedupeKey`) as literals, so the lookup can use the index.
const LIVE_HOLDER_OF_KEY_SQL: &str = "SELECT task_id, run_id FROM agentic_task_queue \
     WHERE dedupe_key = $1 AND dedupe_key IS NOT NULL \
       AND queue_status IN ('queued', 'claimed') \
     LIMIT 1";

/// How many live tasks hold a key starting with a prefix. The predicate
/// spells `idx_task_queue_dedupe_key_live`'s as literals, so the count reads
/// that partial index (live keyed rows only, a small set) rather than the
/// table. `starts_with`, not `LIKE`: a key part may hold `_` or `%`.
const LIVE_UNDER_PREFIX_SQL: &str = "SELECT count(*) AS live FROM agentic_task_queue \
     WHERE dedupe_key IS NOT NULL \
       AND queue_status IN ('queued', 'claimed') \
       AND starts_with(dedupe_key, $1)";

/// The live tasks whose dedupe key starts with `prefix`
/// (`DedupeKey::child_prefix`).
pub async fn count_live_under(db: &impl ConnectionTrait, prefix: &str) -> Result<u64, DbErr> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            LIVE_UNDER_PREFIX_SQL,
            [prefix.into()],
        ))
        .await?;
    let live: i64 = match row {
        Some(row) => row.try_get("", "live")?,
        None => 0,
    };
    Ok(u64::try_from(live).unwrap_or(0))
}

/// What [`enqueue_task_once`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyedEnqueue {
    /// The task was inserted, holding the key.
    Inserted,
    /// A live task (`task_id`, `run_id`) already held the key; nothing was
    /// written.
    Held { task_id: String, run_id: String },
}

/// Insert `task` holding `dedupe_key`, unless a live task already holds it.
///
/// **One statement decides**: `INSERT .. ON CONFLICT DO NOTHING`, with the
/// partial unique index over live keyed rows as the conflict. A second insert
/// of the same key while the first is uncommitted waits for it, then does
/// nothing if it committed, so concurrent callers on any number of replicas
/// queue one task. The holder is read afterwards only to name it.
///
/// **A `task_id` that already exists** is not a new enqueue but a re-enqueue
/// of that task (the upsert [`super::queue::enqueue_task`] does): when no live task holds
/// the key, the existing row is revived through the same upsert, now carrying
/// the key. Should a live task take the key between the two statements, that
/// upsert fails on the index rather than queue the work twice.
pub async fn enqueue_task_once(
    db: &impl ConnectionTrait,
    task: &NewTask<'_>,
    dedupe_key: &str,
) -> Result<KeyedEnqueue, DbErr> {
    let mut model = queued_row(task, now());
    model.dedupe_key = Set(Some(dedupe_key.to_string()));
    let inserted = task_queue::Entity::insert(model.clone())
        .on_conflict(
            sea_orm::sea_query::OnConflict::new()
                .do_nothing()
                .to_owned(),
        )
        .exec_without_returning(db)
        .await?;
    if inserted == 1 {
        return Ok(KeyedEnqueue::Inserted);
    }
    if let Some(row) = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            LIVE_HOLDER_OF_KEY_SQL,
            [dedupe_key.into()],
        ))
        .await?
    {
        return Ok(KeyedEnqueue::Held {
            task_id: row.try_get("", "task_id")?,
            run_id: row.try_get("", "run_id")?,
        });
    }
    // No live holder: the conflict was on `task_id`. Revive that row with the
    // key, as an unkeyed re-enqueue would revive it without one.
    let mut columns = vec![task_queue::Column::DedupeKey];
    columns.extend(REENQUEUE_COLUMNS);
    task_queue::Entity::insert(model)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(task_queue::Column::TaskId)
                .update_columns(columns)
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(KeyedEnqueue::Inserted)
}

/// The index a keyed row's uniqueness lives in (runtime migration
/// `AddTaskQueueDedupeKey`). A unique violation on it names it.
pub const DEDUPE_KEY_INDEX: &str = "idx_task_queue_dedupe_key_live";

/// A finished keyed task that was not revived because another live task holds
/// its key: reviving it would run the same work twice. The key stays on the
/// row (clearing it would let the revived task run beside the live one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyHeld {
    /// The task that was asked to go back to `queued`.
    pub task_id: String,
    pub dedupe_key: String,
    /// The live task holding the key.
    pub holder_task_id: String,
    pub holder_run_id: String,
}

impl std::fmt::Display for KeyHeld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "task {} was not revived: its dedupe key {:?} is held by live task {} (run {}), \
             so the same work is already queued or running",
            self.task_id, self.dedupe_key, self.holder_task_id, self.holder_run_id
        )
    }
}

impl std::error::Error for KeyHeld {}

/// Whether `err` is a unique violation on [`DEDUPE_KEY_INDEX`]: a write that
/// would have made a second live holder of a key.
pub fn is_dedupe_key_conflict(err: &DbErr) -> bool {
    err.to_string().contains(DEDUPE_KEY_INDEX)
}

/// The live task, other than `task_id` itself, holding `task_id`'s key.
/// `None` when the row has no key or nobody else holds it.
pub async fn key_held_against(
    db: &impl ConnectionTrait,
    task_id: &str,
) -> Result<Option<KeyHeld>, DbErr> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT t.dedupe_key, h.task_id, h.run_id \
             FROM agentic_task_queue t \
             JOIN agentic_task_queue h ON h.dedupe_key = t.dedupe_key \
               AND h.task_id <> t.task_id \
               AND h.queue_status IN ('queued', 'claimed') \
             WHERE t.task_id = $1 AND t.dedupe_key IS NOT NULL \
             LIMIT 1",
            [task_id.into()],
        ))
        .await?;
    row.map(|r| {
        Ok(KeyHeld {
            task_id: task_id.to_string(),
            dedupe_key: r.try_get("", "dedupe_key")?,
            holder_task_id: r.try_get("", "task_id")?,
            holder_run_id: r.try_get("", "run_id")?,
        })
    })
    .transpose()
}

/// A revive door's error, explained: a [`DEDUPE_KEY_INDEX`] violation becomes
/// a [`DbErr::Custom`] carrying [`KeyHeld`]'s message, which names the live
/// holder. For the doors whose callers take a `DbErr` (`reset_task_to_queued`,
/// `requeue_task`); a caller that can answer it (the dead-letter console's
/// 409) uses [`key_held_against`] for the typed value. Any other error is
/// returned as it came.
pub async fn explain_revive_err(db: &impl ConnectionTrait, task_id: &str, err: DbErr) -> DbErr {
    if !is_dedupe_key_conflict(&err) {
        return err;
    }
    match key_held_against(db, task_id).await {
        Ok(Some(held)) => DbErr::Custom(held.to_string()),
        // The holder ended between the two statements: still say why.
        _ => DbErr::Custom(format!(
            "task {task_id} was not revived: another live task held its dedupe key ({err})"
        )),
    }
}
