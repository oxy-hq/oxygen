//! `get_run_logs`: opening a chat thread reads every run's state and events in
//! one query. The per-run reads it replaced (`get_effective_run_state` and
//! `get_all_events`, two queries a run) are the oracle: for a thread whose runs
//! cover every branch of the effective state, the batched read must give each
//! run exactly what they gave, in the order of the runs it was handed.
//!
//! Run:
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(thread_run_logs_test)'

use agentic_runtime::crud;
use sea_orm::DatabaseConnection;
use serde_json::{Value, json};
use uuid::Uuid;

use super::eviction_safety_test::test_db;
use super::thread_live_run_test::new_thread;

/// One run on `thread`, its events written in the order given (not `seq`
/// order, so the read has to sort them), then moved to `status`.
async fn seed_run(
    db: &DatabaseConnection,
    thread: Uuid,
    events: &[(i64, &str, Value)],
    status: &str,
) -> String {
    let run_id = Uuid::new_v4().to_string();
    crud::insert_run(
        db,
        &run_id,
        "q",
        Some(thread),
        "analytics",
        None,
        Uuid::new_v4(),
    )
    .await
    .unwrap();
    for (seq, event_type, payload) in events {
        crud::insert_event(db, &run_id, *seq, event_type, payload, 0)
            .await
            .unwrap();
    }
    match status {
        "done" => crud::update_run_done(db, &run_id, "the answer", None).await,
        "failed" => crud::update_run_failed(db, &run_id, "stored error").await,
        other => crud::update_task_status(db, &run_id, other, None).await,
    }
    .unwrap();
    run_id
}

type EventShape = Vec<(i64, String, Value, i32)>;

fn shape(events: &[crud::EventRow]) -> EventShape {
    events
        .iter()
        .map(|e| (e.seq, e.event_type.clone(), e.payload.clone(), e.attempt))
        .collect()
}

#[tokio::test]
async fn run_logs_match_the_per_run_reads_for_every_run_of_a_thread() {
    let db = test_db().await.expect("test db");
    let thread = new_thread(&db).await;
    let error_with_message = json!({ "message": "from the event" });
    // Expected (status, error) per run, beside what the oracle must also say.
    let cases: Vec<(String, (&str, Option<&str>))> = vec![
        (
            // Answered: `done` whatever its events say.
            seed_run(
                &db,
                thread,
                &[
                    (1, "error", error_with_message.clone()),
                    (0, "start", json!({})),
                ],
                "done",
            )
            .await,
            ("done", None),
        ),
        (
            // Last event `error` with a message: that message.
            seed_run(
                &db,
                thread,
                &[
                    (1, "error", error_with_message.clone()),
                    (0, "start", json!({})),
                ],
                "failed",
            )
            .await,
            ("failed", Some("from the event")),
        ),
        (
            // Last event `error` without one: the stored error.
            seed_run(
                &db,
                thread,
                &[(0, "start", json!({})), (1, "error", json!({}))],
                "failed",
            )
            .await,
            ("failed", Some("stored error")),
        ),
        (
            // Last event `done`, no answer stored.
            seed_run(
                &db,
                thread,
                &[
                    (2, "done", json!({})),
                    (0, "start", json!({})),
                    (1, "text", json!({ "t": "a" })),
                ],
                "running",
            )
            .await,
            ("done", None),
        ),
        (
            // No terminal event: the row's status.
            seed_run(&db, thread, &[(0, "start", json!({}))], "running").await,
            ("running", None),
        ),
        (
            // No events at all.
            seed_run(&db, thread, &[], "awaiting_input").await,
            ("suspended", None),
        ),
    ];

    let runs = crud::get_runs_by_thread(&db, thread).await.unwrap();
    assert_eq!(runs.len(), cases.len());
    let logs = crud::get_run_logs(&db, &runs).await.unwrap();
    assert_eq!(logs.len(), runs.len(), "one log per run");

    for (run, log) in runs.iter().zip(&logs) {
        let state = crud::get_effective_run_state(&db, run).await.unwrap();
        let events = crud::get_all_events(&db, &run.id).await.unwrap();
        assert_eq!(
            (log.status.clone(), log.error_message.clone()),
            state,
            "run {}: the batched state differs from get_effective_run_state",
            run.id
        );
        assert_eq!(
            shape(&log.events),
            shape(&events),
            "run {}: the batched events differ from get_all_events",
            run.id
        );
        let seqs: Vec<i64> = log.events.iter().map(|e| e.seq).collect();
        assert!(seqs.windows(2).all(|w| w[0] < w[1]), "events in seq order");

        let (_, (status, error)) = cases
            .iter()
            .find(|(id, _)| *id == run.id)
            .expect("a seeded run");
        assert_eq!(
            (log.status.as_str(), log.error_message.as_deref()),
            (*status, *error),
            "run {}: the case's expected state",
            run.id
        );
    }
}

/// A read that failed degrades a run as the per-run fallbacks did: its row's
/// state (an answered run is `done`), no events.
#[tokio::test]
async fn an_unread_log_is_the_rows_own_state() {
    let db = test_db().await.expect("test db");
    let thread = new_thread(&db).await;
    let answered = seed_run(&db, thread, &[(0, "error", json!({}))], "done").await;
    let suspended = seed_run(&db, thread, &[(0, "done", json!({}))], "awaiting_input").await;
    let runs = crud::get_runs_by_thread(&db, thread).await.unwrap();

    for run in &runs {
        let log = crud::RunLog::unread(run);
        let expected = if run.id == answered {
            ("done", None)
        } else {
            assert_eq!(run.id, suspended);
            ("suspended", None)
        };
        assert_eq!(
            (log.status.as_str(), log.error_message.as_deref()),
            expected
        );
        assert!(log.events.is_empty());
    }
}
