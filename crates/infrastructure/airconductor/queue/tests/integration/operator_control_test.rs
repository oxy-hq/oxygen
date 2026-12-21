//! What an operator runs the queue with: a pause the run selections honour,
//! a history the queue's own trigger writes, and the worker registry.
//!
//! Run:
//!   cargo nextest run -p oxy-airconductor --test integration -E 'test(operator_control_test)'

use std::time::Duration;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use oxy_airconductor::crud;
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, FromQueryResult, Statement,
    TransactionTrait,
};
use uuid::Uuid;

use crate::eviction_safety_test::test_db;
use crate::support::age_run;

/// `agentic_pipeline::recovery::STRANDED_GRACE_SECS`, spelled out (this crate
/// sits below the pipeline).
const GRACE: u64 = 30;

fn spec(kind: &str) -> TaskSpec {
    TaskSpec::Custom {
        kind: kind.into(),
        payload: serde_json::json!({}),
    }
}

/// A root run of `kind` in `workspace` with one `queued` Global row: what a
/// schedule tick leaves behind.
async fn seed_global(db: &DatabaseConnection, kind: &str, workspace: Uuid) -> String {
    let run_id = format!("{kind}-{}", Uuid::new_v4());
    agentic_runtime::crud::insert_run(db, &run_id, "Q", None, kind, None, workspace)
        .await
        .unwrap();
    crud::enqueue_task(
        db,
        &run_id,
        &run_id,
        None,
        &spec(kind),
        None,
        TaskScope::Global,
    )
    .await
    .unwrap();
    run_id
}

/// A pause as the staff console writes it. Never `scope = 'all'` from a test:
/// this database is shared with every other suite, and a row a failed
/// assertion left behind would hold their runs too.
async fn pause(
    db: &impl ConnectionTrait,
    scope: &str,
    target: &str,
    expires_in_secs: Option<i32>,
) -> Uuid {
    let id = Uuid::new_v4();
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO agentic_queue_pauses (id, scope, target, reason, paused_by, expires_at) \
         VALUES ($1, $2, $3, 'test', 'test', now() + make_interval(secs => $4))",
        [
            id.into(),
            scope.into(),
            target.into(),
            expires_in_secs.into(),
        ],
    ))
    .await
    .unwrap();
    id
}

async fn resume(db: &DatabaseConnection, id: Uuid) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM agentic_queue_pauses WHERE id = $1",
        [id.into()],
    ))
    .await
    .unwrap();
}

async fn pending(db: &DatabaseConnection, workspace: Uuid) -> Vec<String> {
    crud::find_pending_global_runs(db, Some(workspace))
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.run_id)
        .collect()
}

#[derive(Debug, FromQueryResult)]
struct Transition {
    from_status: Option<String>,
    to_status: String,
    worker_id: Option<String>,
    retry_attempt: i32,
    elapsed_ms: Option<i64>,
    detail: Option<String>,
}

async fn history(db: &DatabaseConnection, task_id: &str) -> Vec<Transition> {
    Transition::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT from_status, to_status, worker_id, retry_attempt, elapsed_ms, detail \
         FROM agentic_task_transitions WHERE task_id = $1 ORDER BY id",
        [task_id.into()],
    ))
    .all(db)
    .await
    .unwrap()
}

fn steps(history: &[Transition]) -> Vec<(Option<&str>, &str)> {
    history
        .iter()
        .map(|t| (t.from_status.as_deref(), t.to_status.as_str()))
        .collect()
}

// ── Pause ────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_workspace_pause_holds_its_runs_and_no_other_workspaces() {
    let Some(db) = test_db().await else { return };
    let (held_ws, free_ws) = (Uuid::new_v4(), Uuid::new_v4());
    let held = seed_global(&db, "preagg_cycle", held_ws).await;
    let free = seed_global(&db, "preagg_cycle", free_ws).await;
    assert_eq!(pending(&db, held_ws).await, vec![held.clone()]);

    let id = pause(&db, "workspace", &held_ws.to_string(), None).await;
    assert!(pending(&db, held_ws).await.is_empty(), "the pause holds it");
    assert_eq!(pending(&db, free_ws).await, vec![free], "and nothing else");

    // The row is untouched, so lifting the pause is all it takes.
    let row = crud::get_queue_entry(&db, &held).await.unwrap().unwrap();
    assert_eq!(row.queue_status, "queued");
    resume(&db, id).await;
    assert_eq!(pending(&db, held_ws).await, vec![held]);
}

#[tokio::test]
async fn a_kind_pause_holds_that_kind_only() {
    let Some(db) = test_db().await else { return };
    let ws = Uuid::new_v4();
    // A kind of this test's own, so the pause can hold no other suite's run.
    let kind = format!("paused_kind_{}", Uuid::new_v4().simple());
    let held = seed_global(&db, &kind, ws).await;
    let free = seed_global(&db, "preagg_cycle", ws).await;

    let id = pause(&db, "source_type", &kind, None).await;
    assert_eq!(pending(&db, ws).await, vec![free.clone()]);
    resume(&db, id).await;

    let mut both = pending(&db, ws).await;
    both.sort();
    let mut expected = vec![held, free];
    expected.sort();
    assert_eq!(both, expected);
}

#[tokio::test]
async fn an_expired_pause_holds_nothing() {
    let Some(db) = test_db().await else { return };
    let ws = Uuid::new_v4();
    let run = seed_global(&db, "preagg_cycle", ws).await;

    let live = pause(&db, "workspace", &ws.to_string(), Some(3600)).await;
    assert!(pending(&db, ws).await.is_empty());

    // Its expiry passes: no delete, no sweep, and the run is selectable.
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_queue_pauses SET expires_at = now() - interval '1 second' WHERE id = $1",
        [live.into()],
    ))
    .await
    .unwrap();
    assert_eq!(pending(&db, ws).await, vec![run]);
    resume(&db, live).await;
}

#[tokio::test]
async fn a_pause_holds_a_stranded_run_from_recovery_too() {
    let Some(db) = test_db().await else { return };
    let ws = Uuid::new_v4();
    let run_id = format!("workflow-{}", Uuid::new_v4());
    agentic_runtime::crud::insert_run(&db, &run_id, "Q", None, "workflow", None, ws)
        .await
        .unwrap();
    age_run(&db, &run_id, 3600).await;
    let stranded = |db: DatabaseConnection| async move {
        crud::find_stuck_runs(&db, GRACE, Some(ws))
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.run_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(stranded(db.clone()).await, vec![run_id.clone()]);

    let id = pause(&db, "workspace", &ws.to_string(), None).await;
    assert!(stranded(db.clone()).await.is_empty());
    resume(&db, id).await;
    assert_eq!(stranded(db.clone()).await, vec![run_id]);
}

/// The whole-queue scope, read through the predicate itself inside a
/// transaction that is rolled back: the row never exists for another suite.
#[tokio::test]
async fn a_whole_queue_pause_covers_every_run() {
    let Some(db) = test_db().await else { return };
    let run = seed_global(&db, "preagg_cycle", Uuid::new_v4()).await;
    let is_paused = format!(
        "SELECT {} AS paused FROM agentic_runs r WHERE r.id = $1",
        crud::run_is_paused_sql("r")
    );
    #[derive(FromQueryResult)]
    struct Row {
        paused: bool,
    }

    let txn = db.begin().await.unwrap();
    let read = |sql: String, run: String| {
        Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, [run.into()])
    };
    let before = Row::find_by_statement(read(is_paused.clone(), run.clone()))
        .one(&txn)
        .await
        .unwrap()
        .unwrap();
    assert!(!before.paused);

    pause(&txn, "all", "", None).await;
    let after = Row::find_by_statement(read(is_paused, run))
        .one(&txn)
        .await
        .unwrap()
        .unwrap();
    assert!(after.paused);
    txn.rollback().await.unwrap();
}

// ── History ──────────────────────────────────────────────────────────────────

#[tokio::test]
async fn the_queue_writes_a_tasks_history_and_a_heartbeat_is_not_in_it() {
    let Some(db) = test_db().await else { return };
    let run = seed_global(&db, "preagg_cycle", Uuid::new_v4()).await;
    let worker = format!("history-{}", Uuid::new_v4().simple());

    let claimed = crud::claim_task_under_root(&db, &worker, &run)
        .await
        .unwrap()
        .expect("the queued row is claimable");
    let epoch = Some(claimed.claim_epoch);
    for _ in 0..3 {
        assert!(
            crud::update_queue_heartbeat(&db, &run, &worker, epoch)
                .await
                .unwrap()
        );
    }
    crud::complete_queue_task(&db, &run, &worker, epoch)
        .await
        .unwrap();

    let history = history(&db, &run).await;
    assert_eq!(
        steps(&history),
        vec![
            (None, "queued"),
            (Some("queued"), "claimed"),
            (Some("claimed"), "completed"),
        ],
        "{history:?}"
    );
    assert_eq!(history[0].elapsed_ms, None, "nothing preceded the enqueue");
    assert!(history[1].elapsed_ms.is_some(), "the wait before the claim");
    assert!(history[2].elapsed_ms.is_some(), "the execution");
    // The terminal write clears nothing the history needs: the worker that
    // held the claim is still named on the row that ended it.
    assert_eq!(history[1].worker_id.as_deref(), Some(worker.as_str()));
    assert_eq!(history[2].worker_id.as_deref(), Some(worker.as_str()));
}

/// Postgres `text` refuses a NUL byte. An error carrying one must still buy
/// the task its retry: before the error was stored, the requeue could not
/// fail on what the error said.
#[tokio::test]
async fn an_error_with_a_nul_byte_still_requeues_the_attempt() {
    let Some(db) = test_db().await else { return };
    let run = seed_global(&db, "preagg_cycle", Uuid::new_v4()).await;
    let worker = format!("retry-nul-{}", Uuid::new_v4().simple());
    let claimed = crud::claim_task_under_root(&db, &worker, &run)
        .await
        .unwrap()
        .unwrap();

    let attempt = crud::FailedAttempt {
        task_id: &run,
        worker_id: &worker,
        claim_epoch: Some(claimed.claim_epoch),
        spent: 0,
    };
    let requeued =
        crud::requeue_failed_attempt(&db, attempt, Duration::from_secs(60), "exit 1\0core")
            .await
            .expect("a NUL in the error does not fail the write");
    assert!(requeued);

    let row = crud::get_queue_entry(&db, &run).await.unwrap().unwrap();
    assert_eq!(row.retry_attempt, 1);
    assert_eq!(row.last_error.as_deref(), Some("exit 1\u{FFFD}core"));
}

#[tokio::test]
async fn a_retried_attempt_leaves_its_error_on_the_row_and_in_the_history() {
    let Some(db) = test_db().await else { return };
    let run = seed_global(&db, "preagg_cycle", Uuid::new_v4()).await;
    let worker = format!("retry-{}", Uuid::new_v4().simple());
    let claimed = crud::claim_task_under_root(&db, &worker, &run)
        .await
        .unwrap()
        .unwrap();

    let long_error = format!("upstream refused: {}", "x".repeat(5_000));
    let attempt = crud::FailedAttempt {
        task_id: &run,
        worker_id: &worker,
        claim_epoch: Some(claimed.claim_epoch),
        spent: 0,
    };
    let requeued = crud::requeue_failed_attempt(&db, attempt, Duration::from_secs(60), &long_error)
        .await
        .unwrap();
    assert!(requeued);

    let row = crud::get_queue_entry(&db, &run).await.unwrap().unwrap();
    let kept = row.last_error.expect("the attempt's error is kept");
    assert!(kept.starts_with("upstream refused: "));
    assert_eq!(kept.chars().count(), crud::MAX_LAST_ERROR_CHARS);

    let history = history(&db, &run).await;
    let retry = history.last().unwrap();
    assert_eq!(
        (retry.from_status.as_deref(), retry.to_status.as_str()),
        (Some("claimed"), "queued")
    );
    assert_eq!(retry.retry_attempt, 1);
    assert_eq!(retry.detail.as_deref(), Some(kept.as_str()));

    // A fresh enqueue of the same task is a first attempt that failed nothing:
    // the count resets, and the column is left as it was (an enqueue does not
    // write it), which is why readers show it only while `retry_attempt > 0`
    // or the row is `failed`.
    crud::enqueue_task(
        &db,
        &run,
        &run,
        None,
        &spec("preagg_cycle"),
        None,
        TaskScope::Global,
    )
    .await
    .unwrap();
    let row = crud::get_queue_entry(&db, &run).await.unwrap().unwrap();
    assert_eq!(row.retry_attempt, 0);
    assert_eq!(row.last_error.as_deref(), Some(kept.as_str()));

    // That life then fails with no error recorded (a sweep, a stamp inside a
    // caller's transaction): the row must not show the earlier life's error
    // as its own, on the row or in the history.
    let worker = format!("relife-{}", Uuid::new_v4().simple());
    let claimed = crud::claim_task_under_root(&db, &worker, &run)
        .await
        .unwrap()
        .expect("the fresh enqueue is claimable");
    let stamped = crud::fail_queue_task(&db, &run, &worker, Some(claimed.claim_epoch))
        .await
        .unwrap();
    assert_eq!(stamped, agentic_core::airconductor::TerminalWrite::Stamped);
    let row = crud::get_queue_entry(&db, &run).await.unwrap().unwrap();
    assert_eq!(row.queue_status, "failed");
    assert_eq!(row.last_error, None);
    let ended = self::history(&db, &run).await;
    let ended = ended.last().unwrap();
    assert_eq!(ended.to_status, "failed");
    assert_eq!(ended.detail, None);
}

/// A task that fails with the same words in two lives says why both times:
/// the history must not take a repeated error for one an earlier life left.
#[tokio::test]
async fn a_task_failing_again_with_the_same_error_still_says_why() {
    use agentic_core::airconductor::TerminalWrite;

    let Some(db) = test_db().await else { return };
    let run = seed_global(&db, "preagg_cycle", Uuid::new_v4()).await;
    let why = "timed out: stopped after its 30 min execution limit";
    for life in 0..2 {
        if life > 0 {
            crud::enqueue_task(
                &db,
                &run,
                &run,
                None,
                &spec("preagg_cycle"),
                None,
                TaskScope::Global,
            )
            .await
            .unwrap();
        }
        let worker = format!("same-error-{life}-{}", Uuid::new_v4().simple());
        let claimed = crud::claim_task_under_root(&db, &worker, &run)
            .await
            .unwrap()
            .expect("each life is claimable");
        let stamped =
            crud::fail_queue_task_recording(&db, &run, &worker, Some(claimed.claim_epoch), why)
                .await
                .unwrap();
        assert_eq!(stamped, TerminalWrite::Stamped, "life {life}");
        let steps = history(&db, &run).await;
        let ended = steps.last().unwrap();
        assert_eq!(ended.to_status, "failed", "life {life}");
        assert_eq!(ended.detail.as_deref(), Some(why), "life {life}");
    }
}

/// A task that ends `failed` says why on its row: the worker's execution
/// limit, a refused start, whatever its executor reported. And the row is
/// then closed to the attempt that failed it: a task that ignored its stop
/// and finishes later writes nothing.
#[tokio::test]
async fn a_failed_task_keeps_its_error_and_refuses_the_attempts_late_write() {
    use agentic_core::airconductor::TerminalWrite;
    use agentic_core::execution_limit::timed_out_still_running;

    let Some(db) = test_db().await else { return };
    let run = seed_global(&db, "preagg_cycle", Uuid::new_v4()).await;
    let worker = format!("limit-{}", Uuid::new_v4().simple());
    let claimed = crud::claim_task_under_root(&db, &worker, &run)
        .await
        .unwrap()
        .unwrap();
    let claim = Some(claimed.claim_epoch);

    let why = timed_out_still_running(Duration::from_secs(3_600), Duration::from_secs(30));
    let stamped = crud::fail_queue_task_recording(&db, &run, &worker, claim, &why)
        .await
        .unwrap();
    assert_eq!(stamped, TerminalWrite::Stamped);
    let row = crud::get_queue_entry(&db, &run).await.unwrap().unwrap();
    assert_eq!(row.queue_status, "failed");
    assert_eq!(row.last_error.as_deref(), Some(why.as_str()));
    let history = history(&db, &run).await;
    let ended = history.last().unwrap();
    assert_eq!(
        (ended.from_status.as_deref(), ended.to_status.as_str()),
        (Some("claimed"), "failed")
    );
    assert_eq!(ended.detail.as_deref(), Some(why.as_str()));

    // The abandoned attempt reports `Done` after all: first terminal wins.
    let late = crud::complete_queue_task(&db, &run, &worker, claim)
        .await
        .unwrap();
    assert_eq!(late, TerminalWrite::AlreadyTerminal);
    let row = crud::get_queue_entry(&db, &run).await.unwrap().unwrap();
    assert_eq!(row.queue_status, "failed");
    assert_eq!(row.last_error.as_deref(), Some(why.as_str()));
}

/// A timed-out attempt whose retry has been claimed is fenced out: its claim
/// is not the row's any more, so its outcome, its failure and its heartbeat
/// all match nothing, and the retry's claim is untouched.
#[tokio::test]
async fn a_timed_out_attempt_cannot_write_once_its_retry_is_claimed() {
    use agentic_core::airconductor::TerminalWrite;
    use agentic_core::execution_limit::timed_out;

    let Some(db) = test_db().await else { return };
    let run = seed_global(&db, "preagg_cycle", Uuid::new_v4()).await;
    // One process, so one worker id: only the claim's epoch tells the
    // attempts apart.
    let worker = format!("limit-retry-{}", Uuid::new_v4().simple());
    let first = crud::claim_task_under_root(&db, &worker, &run)
        .await
        .unwrap()
        .unwrap();
    let why = timed_out(Duration::from_secs(60));
    let attempt = crud::FailedAttempt {
        task_id: &run,
        worker_id: &worker,
        claim_epoch: Some(first.claim_epoch),
        spent: 0,
    };
    assert!(
        crud::requeue_failed_attempt(&db, attempt, Duration::ZERO, &why)
            .await
            .unwrap()
    );
    let second = crud::claim_task_under_root(&db, &worker, &run)
        .await
        .unwrap()
        .expect("the retry is claimable once its backoff has passed");
    assert_ne!(first.claim_epoch, second.claim_epoch);

    let stale = Some(first.claim_epoch);
    assert_eq!(
        crud::complete_queue_task(&db, &run, &worker, stale)
            .await
            .unwrap(),
        TerminalWrite::NotOwned
    );
    assert_eq!(
        crud::fail_queue_task_recording(&db, &run, &worker, stale, "late failure")
            .await
            .unwrap(),
        TerminalWrite::NotOwned
    );
    assert!(
        !crud::update_queue_heartbeat(&db, &run, &worker, stale)
            .await
            .unwrap(),
        "a stale attempt's beat must not keep the retry's claim alive"
    );

    let row = crud::get_queue_entry(&db, &run).await.unwrap().unwrap();
    assert_eq!(row.queue_status, "claimed");
    assert_eq!(row.claim_epoch, second.claim_epoch);
    assert_eq!(row.retry_attempt, 1);
    assert_eq!(row.last_error.as_deref(), Some(why.as_str()));
}

#[tokio::test]
async fn old_history_is_pruned_by_age_and_recent_history_kept() {
    let Some(db) = test_db().await else { return };
    let run = seed_global(&db, "preagg_cycle", Uuid::new_v4()).await;
    let worker = format!("prune-{}", Uuid::new_v4().simple());
    crud::claim_task_under_root(&db, &worker, &run)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(history(&db, &run).await.len(), 2);

    // The enqueue happened two days ago; the claim just now.
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_transitions SET at = now() - interval '2 days' \
         WHERE task_id = $1 AND from_status IS NULL",
        [run.as_str().into()],
    ))
    .await
    .unwrap();
    // A window no other suite's rows are older than, so only this one goes.
    crud::purge_old_transitions(&db, Duration::from_secs(36 * 3600))
        .await
        .unwrap();
    assert_eq!(
        steps(&history(&db, &run).await),
        vec![(Some("queued"), "claimed")]
    );

    // And the rest goes with its task.
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM agentic_task_queue WHERE task_id = $1",
        [run.as_str().into()],
    ))
    .await
    .unwrap();
    assert!(history(&db, &run).await.is_empty());
}

// ── Worker registry ──────────────────────────────────────────────────────────

#[derive(Debug, FromQueryResult)]
struct WorkerRow {
    role: String,
    host: String,
    max_inflight: i32,
    stopped: bool,
    beats_after_start: bool,
}

async fn worker_row(db: &DatabaseConnection, worker_id: &str) -> Option<WorkerRow> {
    WorkerRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT role, host, max_inflight, stopped_at IS NOT NULL AS stopped, \
                last_seen_at > started_at AS beats_after_start \
         FROM agentic_workers WHERE worker_id = $1",
        [worker_id.into()],
    ))
    .one(db)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_worker_registers_beats_stops_and_is_live_again_if_it_beats() {
    let Some(db) = test_db().await else { return };
    let worker_id = format!(
        "test·registry-host·{}",
        &Uuid::new_v4().simple().to_string()[..8]
    );
    let registration = crud::WorkerRegistration {
        worker_id: worker_id.clone(),
        role: "worker".into(),
        host: crud::host_of_worker_id(&worker_id).to_string(),
        version: "0.0.0-test".into(),
        commit_sha: None,
        max_inflight: 32,
    };
    assert!(worker_row(&db, &worker_id).await.is_none());

    crud::heartbeat_worker(&db, &registration).await.unwrap();
    let first = worker_row(&db, &worker_id).await.unwrap();
    assert_eq!(
        (first.role.as_str(), first.host.as_str(), first.max_inflight),
        ("worker", "registry-host", 32)
    );
    assert!(!first.stopped && !first.beats_after_start);

    // A second beat refreshes the one row; it does not restart the worker.
    crud::heartbeat_worker(&db, &registration).await.unwrap();
    assert!(worker_row(&db, &worker_id).await.unwrap().beats_after_start);

    assert!(crud::mark_worker_stopped(&db, &worker_id).await.unwrap());
    assert!(worker_row(&db, &worker_id).await.unwrap().stopped);
    assert!(
        !crud::mark_worker_stopped(&db, &worker_id).await.unwrap(),
        "a second stop writes nothing"
    );

    crud::heartbeat_worker(&db, &registration).await.unwrap();
    assert!(!worker_row(&db, &worker_id).await.unwrap().stopped);

    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM agentic_workers WHERE worker_id = $1",
        [worker_id.into()],
    ))
    .await
    .unwrap();
}

/// Retention deletes in batches, oldest first, and a pass that meets its cap
/// leaves the rest for the next one. The window is ten years and the rows are
/// aged twenty, so on this shared database the pass can only see its own rows.
#[tokio::test]
async fn retention_deletes_in_batches_and_never_a_live_row() {
    let Some(db) = test_db().await else { return };
    let ws = Uuid::new_v4();
    let kind = format!("prune-{}", Uuid::new_v4().simple());
    let mut ended = Vec::new();
    for _ in 0..5 {
        ended.push(seed_global(&db, &kind, ws).await);
    }
    let live = seed_global(&db, &kind, ws).await;
    for (i, run_id) in ended.iter().enumerate() {
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_task_queue \
             SET queue_status = 'completed', \
                 updated_at = now() - interval '20 years' - make_interval(days => $2) \
             WHERE task_id = $1",
            [run_id.clone().into(), (i as i32).into()],
        ))
        .await
        .unwrap();
    }
    // As old, and still queued: retention never takes a row that can run.
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue SET updated_at = now() - interval '20 years' \
         WHERE task_id = $1",
        [live.clone().into()],
    ))
    .await
    .unwrap();

    let ten_years = Duration::from_secs(10 * 365 * 24 * 3600);
    let capped = crud::purge_completed_tasks_with_limits(
        &db,
        ten_years,
        crud::PurgeLimits {
            batch: 2,
            max_batches: 1,
        },
    )
    .await
    .unwrap();
    assert_eq!(capped, 2, "one batch of two, then the cap");
    // Oldest first: the two aged furthest are the two that went.
    for gone in &ended[3..] {
        assert!(crud::get_queue_entry(&db, gone).await.unwrap().is_none());
    }
    for kept in &ended[..3] {
        assert!(crud::get_queue_entry(&db, kept).await.unwrap().is_some());
    }

    let rest = crud::purge_completed_tasks_with_limits(
        &db,
        ten_years,
        crud::PurgeLimits {
            batch: 2,
            max_batches: 10,
        },
    )
    .await
    .unwrap();
    assert_eq!(rest, 3, "two full-or-short batches drain what is left");
    let live_row = crud::get_queue_entry(&db, &live).await.unwrap();
    assert_eq!(live_row.unwrap().queue_status, "queued");
}
