//! The run-record writes and reads the orchestrator makes on a task tree's
//! `agentic_runs` rows: a delegated child's row, the delegation state merged
//! into its parent, a suspension with its checkpoint, the attempt counter, and
//! the tree's ids (domain AC1b).
//!
//! They touch the run record only (`agentic_runs` and `agentic_run_suspensions`),
//! which agentic-runtime keeps when the orchestrator leaves it (AC1), so they
//! live with the rest of the record. Moved here unchanged from
//! `orchestrator::crud::{outcomes, recovery}`; `crud::*` re-exports them at the
//! same names.

use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveValue::*, DatabaseConnection, DbErr, EntityTrait, TransactionTrait};
use serde_json::Value;

use super::{now, transition_run};
use crate::lifecycle::entity::{run, run_suspension};

/// Atomically update a run's status AND persist suspension data in a single
/// transaction. Combines `transition_run` + `upsert_suspension`.
pub async fn suspend_with_data_txn(
    db: &DatabaseConnection,
    run_id: &str,
    task_status: &str,
    task_metadata: Option<Value>,
    prompt: &str,
    suggestions: &[String],
    resume_data: &agentic_core::human_input::SuspendedRunData,
) -> Result<(), DbErr> {
    let ts = now();
    let txn = db.begin().await?;

    // 1. Update run status + metadata.
    update_task_status_merging_metadata(&txn, run_id, task_status, task_metadata).await?;

    // 2. Upsert suspension data.
    let suggestions_val: Value = serde_json::to_value(suggestions).unwrap();
    let resume_val: Value = serde_json::to_value(resume_data).unwrap();
    let suspension = run_suspension::ActiveModel {
        run_id: Set(run_id.to_string()),
        prompt: Set(prompt.to_string()),
        suggestions: Set(suggestions_val),
        resume_data: Set(resume_val),
        created_at: Set(ts),
    };
    run_suspension::Entity::insert(suspension)
        .on_conflict(
            OnConflict::column(run_suspension::Column::RunId)
                .update_columns([
                    run_suspension::Column::Prompt,
                    run_suspension::Column::Suggestions,
                    run_suspension::Column::ResumeData,
                    // Tracks the CURRENT suspension, not the run's first — see
                    // `lifecycle::crud::suspension::upsert_suspension`, which
                    // carries the full reasoning. This is the hot path for
                    // delegation (every suspended step lands here), so it is the
                    // one that must not go stale.
                    run_suspension::Column::CreatedAt,
                ])
                .to_owned(),
        )
        .exec(&txn)
        .await?;

    txn.commit().await
}

/// Set a run's status and **merge** `task_metadata` into what the row has.
///
/// Merge, not replace: a delegated child's row already carries
/// `{policy, original_spec}` from [`insert_child_run`], and when that child
/// delegates in turn its fan-out state lands here. Replacing the column threw
/// the `original_spec` away, and resuming the child is precisely what reads it
/// back — a delegated run has `metadata = None`, so the executor recovers its
/// `agent_id` from `task_metadata.original_spec.agent_id`, found nothing, and
/// failed with "resume: agent_id is empty". A top-level merge (`||`) still
/// overwrites the keys being written, so a second delegation replaces the
/// first one's `child_task_ids` as before. A row whose column is not an
/// object (absent, or JSON `null`) starts from `{}`.
///
/// Every coordinator write of delegation state goes through here: the
/// suspension itself, and each child result folded into `completed`
/// (`Coordinator::record_child_result`) — that one rewrote the whole column too.
pub async fn update_task_status_merging_metadata<C: sea_orm::ConnectionTrait>(
    db: &C,
    run_id: &str,
    task_status: &str,
    task_metadata: Option<Value>,
) -> Result<(), DbErr> {
    use sea_orm::{DatabaseBackend, Statement};
    let sql = "\
        UPDATE agentic_runs SET task_status = $1, updated_at = $2, \
            task_metadata = CASE WHEN $3::jsonb IS NULL THEN task_metadata \
                ELSE (CASE WHEN jsonb_typeof(task_metadata) = 'object' \
                      THEN task_metadata ELSE '{}'::jsonb END) || $3::jsonb END \
        WHERE id = $4";
    let result = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            [
                task_status.into(),
                now().into(),
                task_metadata.into(),
                run_id.into(),
            ],
        ))
        .await?;
    if result.rows_affected() == 0 {
        // What `Entity::update` reported for a missing row before this was SQL.
        return Err(DbErr::RecordNotUpdated);
    }
    Ok(())
}

/// Create a child run with its initial task_metadata (policy/spec for recovery)
/// in a single INSERT. Combines what was previously `insert_run_with_parent` +
/// `update_task_status(child, "running", metadata)` — two round trips → one.
///
/// The queue entry is NOT included — the caller must still call
/// `transport.assign()` to enqueue the task for worker pickup.
pub async fn insert_child_run(
    db: &DatabaseConnection,
    child_run_id: &str,
    parent_run_id: &str,
    question: &str,
    source_type: &str,
    attempt: i32,
    task_metadata: Option<Value>,
) -> Result<(), DbErr> {
    // Inherit the parent's workspace_id so out-of-process drivers can
    // route every row in a task tree to the same `PlatformContext`. One
    // extra round-trip here on each delegation; coordinator caches this
    // via the `run` model once it's loaded, so the lookup is bounded.
    let parent = run::Entity::find_by_id(parent_run_id.to_string())
        .one(db)
        .await?
        .ok_or_else(|| {
            DbErr::RecordNotFound(format!(
                "insert_child_run: parent run {parent_run_id} not found"
            ))
        })?;
    let workspace_id = parent.workspace_id;

    let ts = now();
    let run_model = run::ActiveModel {
        id: Set(child_run_id.to_string()),
        question: Set(question.to_string()),
        answer: Set(None),
        error_message: Set(None),
        thread_id: Set(None),
        source_type: Set(Some(source_type.to_string())),
        metadata: Set(None),
        parent_run_id: Set(Some(parent_run_id.to_string())),
        schedule_id: Set(None),
        task_status: Set(Some("running".to_string())),
        task_metadata: Set(task_metadata),
        attempt: Set(attempt),
        recovery_requested_at: Set(None),
        driver_id: Set(None),
        driver_heartbeat_at: Set(None),
        cancel_requested_at: Set(None),
        workspace_id: Set(workspace_id),
        created_at: Set(ts),
        updated_at: Set(ts),
    };
    run::Entity::insert(run_model).exec(db).await?;
    Ok(())
}

/// Get the answer column from a run (used during recovery to fill in
/// outcomes that were persisted on the child but not yet in the outcomes table).
pub async fn get_run_answer(
    db: &DatabaseConnection,
    run_id: &str,
) -> Result<Option<String>, DbErr> {
    let run = run::Entity::find_by_id(run_id.to_string()).one(db).await?;
    Ok(run.and_then(|r| r.answer))
}

/// Mark a run as failed during recovery (when resume itself fails).
pub async fn mark_recovery_failed(
    db: &DatabaseConnection,
    run_id: &str,
    error: &str,
) -> Result<(), DbErr> {
    transition_run(
        db,
        run_id,
        "failed",
        None,
        None,
        Some(&format!("recovery failed: {error}")),
    )
    .await
}

/// Get the max child counter across all runs in a task tree.
///
/// Scans all `agentic_runs` whose ID starts with `root_run_id` and extracts
/// the numeric counter suffix to determine the next safe counter value.
/// This queries the DB directly rather than relying on the in-memory task tree,
/// ensuring we account for children that may have been created by previous
/// recovery attempts even if they're not in the loaded tree.
pub async fn get_max_child_counter(
    db: &DatabaseConnection,
    root_run_id: &str,
) -> Result<u64, DbErr> {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

    // Query all run IDs that are descendants of this root.
    let stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT id FROM agentic_runs WHERE id LIKE $1 AND id != $2",
        [format!("{root_run_id}.%").into(), root_run_id.into()],
    );
    let rows = db.query_all_raw(stmt).await?;

    let mut max_counter: u64 = 0;
    for row in rows {
        let id: String = row.try_get("", "id")?;
        // Check every segment, not just the last, to catch nested IDs.
        for segment in id.split('.') {
            if let Some(gen_str) = segment.strip_prefix('a') {
                if let Some((_, c)) = gen_str.split_once('_')
                    && let Ok(c) = c.parse::<u64>()
                {
                    max_counter = max_counter.max(c);
                }
            } else if let Some(gen_str) = segment.strip_prefix('g') {
                if let Some((_, c)) = gen_str.split_once('_')
                    && let Ok(c) = c.parse::<u64>()
                {
                    max_counter = max_counter.max(c);
                }
            } else if let Ok(n) = segment.parse::<u64>() {
                max_counter = max_counter.max(n);
            }
        }
    }

    Ok(max_counter)
}

/// Increment the attempt counter for a run and return the new value.
pub async fn increment_attempt(db: &DatabaseConnection, run_id: &str) -> Result<i32, DbErr> {
    use sea_orm::{DatabaseBackend, FromQueryResult, Statement};

    #[derive(FromQueryResult)]
    struct Row {
        attempt: i32,
    }

    // Single atomic statement rather than SELECT-then-UPDATE. The caller holds
    // the driver lease, so a concurrent bump is not reachable today — but a lost
    // update here would silently *un-bound* the recovery budget this feeds, and
    // that is not a property worth resting on a second mechanism being correct.
    // Same round-trip count either way.
    Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_runs SET attempt = attempt + 1, updated_at = now() \
         WHERE id = $1 RETURNING attempt",
        [run_id.into()],
    ))
    .one(db)
    .await?
    .map(|r| r.attempt)
    .ok_or_else(|| DbErr::RecordNotFound(run_id.to_string()))
}

/// The **root** run id that owns `task_id` — itself for a root task, the
/// prefix for a `run_id.N` descendant.
///
/// Reads `agentic_runs`, which has no root column, so it matches by id shape
/// rather than by the queue's `root_task_id` (which the dead-lettered row
/// could also answer). `None` means the run row is gone, which is not an
/// error — the caller has nothing left to retire.
///
/// **`ORDER BY length(id) ASC` is the whole correctness of this function.**
/// A delegated child's RUN id is its TASK id (`coordinator::suspension` sets
/// `child_run_id = child_id = format!("{task_id}.{n}")`), so for `root.1` both
/// `root.1` and `root` satisfy the predicate and the ordering alone decides
/// which comes back. `DESC` returns the child — which retires the child run
/// and leaves the parent in `delegating`/`waiting_on_child` with no live queue
/// row and nothing to wake it (`find_stuck_runs` selects roots only). That is
/// the same "reads as in flight for ever"
/// one level up, which is what the caller exists to stop.
///
/// Shortest match is the root because a root id never contains `.` — every
/// dot in a task id was put there by the delegation counter.
pub async fn owning_run_id(
    db: &DatabaseConnection,
    task_id: &str,
) -> Result<Option<String>, DbErr> {
    use sea_orm::{DatabaseBackend, FromQueryResult, Statement};

    #[derive(FromQueryResult)]
    struct Row {
        id: String,
    }

    // `$1 LIKE id || '.%'` is not sargable, so this is a scan of
    // `agentic_runs`. Acceptable here and nowhere hotter: it runs once per
    // dead-letter, which is a task that has already spent its entire wait
    // budget failing to run. Some run ids do carry `_` (the custom-app task
    // kinds, `custom_app_sandbox_oltp:…`), a LIKE wildcard; a wrong match needs
    // another run whose id differs only where this one has a `_`, which no
    // producer mints (`tree_scope_test` pins the queue side of this).
    Ok(Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT id FROM agentic_runs \
          WHERE id = $1 OR $1 LIKE id || '.%' \
          ORDER BY length(id) ASC LIMIT 1",
        [task_id.into()],
    ))
    .one(db)
    .await?
    .map(|r| r.id))
}

/// End a delegated child's run row inside the caller's transaction: its
/// status, and `answer` for a child that finished or `error_message` for one
/// that did not (`None` leaves the column as it is). The run half of a
/// child's end (the coordinator's `child_end`, once
/// `complete_child_{done,failed}_txn`), which writes the child's outcome row in
/// the same transaction; moved here unchanged (domain AC1b).
pub async fn complete_child_run<C: sea_orm::ConnectionTrait>(
    db: &C,
    run_id: &str,
    task_status: &str,
    answer: Option<&str>,
    error_message: Option<&str>,
) -> Result<(), DbErr> {
    let model = run::ActiveModel {
        id: Set(run_id.to_string()),
        task_status: Set(Some(task_status.to_string())),
        answer: answer.map_or(NotSet, |a| Set(Some(a.to_string()))),
        error_message: error_message.map_or(NotSet, |e| Set(Some(e.to_string()))),
        updated_at: Set(now()),
        ..Default::default()
    };
    run::Entity::update(model).exec(db).await?;
    Ok(())
}

/// Fail run `run_id` and every non-terminal run in its tree with
/// `error_message`, inside the caller's transaction, and wake the tree's
/// streams. The run half of the orchestrator's `retire_run`, which cancels the
/// tree's queue rows first on the same transaction; moved here unchanged
/// (domain AC1b).
///
/// Mirrors `transition_run`'s terminal path, including releasing the driver
/// lease — a terminal run needs no driver.
///
/// **The whole task tree, not just the root**, and on the same predicate
/// the queue cancel before it uses. The two halves were asymmetric: the
/// queue side has always cancelled every row under `run_id`, while this one
/// touched a single `agentic_runs` row. That left a retired root's children
/// non-terminal — `running`, with a `dead` or `cancelled` queue row and
/// nothing in the steady state that could advance them.
///
/// Not permanent, and the earlier version of this comment overstated it:
/// `cleanup_stale_runs`' SECOND pass selects children with a non-null
/// `parent_run_id` in the non-terminal set and fails them once the parent
/// is terminal, so a stranded child does converge to `failed`. But that
/// runs at **`oxy serve` startup only** (`router::entry`'s
/// `new_agentic_state`; `WorkerRuntime` deliberately skips it), so the
/// reconciliation is a restart, not a sweep on any cadence — the child is
/// non-terminal for however long this deployment stays up.
///
/// Closing it here removes the dependency on that restart entirely: the row
/// goes terminal in the same transaction that retires its root. Leaving a
/// run row stuck non-terminal is the exact defect this function exists to
/// fix, so leaving one behind in the fix is not a trade worth making.
///
/// `NOT IN (<terminal>)` so a child that already finished keeps its own
/// outcome: a delegation can complete and report before a later sibling
/// strands the root, and overwriting that `done` with `failed` would
/// rewrite history rather than close it. The terminal set is
/// `lifecycle::crud`'s (`done | failed | cancelled | timed_out`). The
/// `IS NULL` disjunct is load-bearing, not defensive: `x NOT IN (…)` is
/// NULL — not true — for a NULL column, so without it a run with no status
/// yet would never be retired.
///
/// Same sargability cost as `owning_run_id`, and bounded for a
/// different reason: `id LIKE $1 || '.%'` cannot use the PK btree, so this
/// scans `agentic_runs` where it used to be a PK lookup. What bounds it is
/// that the queue cancel before it is what de-selects the run from
/// `find_pending_global_runs` (which requires a `queued` row), so a caller
/// like `retire_orphaned_runs` fires once per orphan rather than once per
/// latency tick. `cancel_queued_tasks_for_run` already pays the identical
/// cost on the larger `agentic_task_queue`.
pub async fn fail_tree<C: sea_orm::ConnectionTrait>(
    db: &C,
    run_id: &str,
    error_message: &str,
) -> Result<(), DbErr> {
    use sea_orm::{DatabaseBackend, Statement};

    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_runs \
            SET task_status = 'failed', error_message = $2, \
                driver_id = NULL, driver_heartbeat_at = NULL, updated_at = now() \
          WHERE (id = $1 OR id LIKE $1 || '.%') \
            AND (task_status IS NULL \
                 OR task_status NOT IN ('done', 'failed', 'cancelled', 'timed_out'))",
        [run_id.into(), error_message.into()],
    ))
    .await?;
    // Row-only terminal transition for the whole tree: wake its streams.
    super::notify_run_events(db, run_id).await
}

/// Write run `run_id`'s terminal `task_status`, with its `answer` or `error`
/// when given (`None` keeps the column), and wake its streams, inside the
/// caller's transaction. An automation decision's terminal write; moved here
/// unchanged from `agentic-automation`'s decision commit (domain AC1d).
pub async fn set_run_terminal<C: sea_orm::ConnectionTrait>(
    db: &C,
    run_id: &str,
    task_status: &str,
    answer: Option<&str>,
    error: Option<&str>,
) -> Result<(), DbErr> {
    use sea_orm::{DatabaseBackend, Statement};

    let sql = "\
        UPDATE agentic_runs \
        SET task_status = $1, \
            answer = COALESCE($2, answer), \
            error_message = COALESCE($3, error_message), \
            updated_at = $4 \
        WHERE id = $5";
    let stmt = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        [
            task_status.into(),
            answer.into(),
            error.into(),
            chrono::Utc::now().fixed_offset().into(),
            run_id.into(),
        ],
    );
    db.execute_raw(stmt).await?;
    // A terminal decision with no events to append still changes what the
    // run's streams should do; Postgres collapses this with the append's
    // notification when both are in this transaction.
    super::notify_run_events(db, run_id).await
}

/// Append `events` to run `run_id`'s log after the highest `seq` it has (from
/// `0` for an empty log), inside the caller's transaction. Through
/// [`super::append_events`], one multi-row `INSERT` carrying the
/// `NOTIFY oxy_run_events` the run's streams park on: a queued automation run
/// is driven on whichever pod claimed it, and the pod serving its stream
/// learns of these rows from that notification. Nothing for no events. Moved
/// here unchanged from `agentic-automation`'s decision commit (domain AC1d).
pub async fn append_events_after_last<C: sea_orm::ConnectionTrait>(
    db: &C,
    run_id: &str,
    events: &[(String, Value)],
    attempt: i32,
) -> Result<(), DbErr> {
    use sea_orm::{DatabaseBackend, FromQueryResult, Statement};

    #[derive(FromQueryResult)]
    struct MaxSeqRow {
        max_seq: Option<i64>,
    }

    if events.is_empty() {
        return Ok(());
    }
    let row = MaxSeqRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT MAX(seq) AS max_seq FROM agentic_run_events WHERE run_id = $1",
        [run_id.into()],
    ))
    .one(db)
    .await?;
    let next_seq = row.and_then(|r| r.max_seq).map(|s| s + 1).unwrap_or(0);
    super::append_events(db, run_id, next_seq, events, attempt).await
}
