//! Review I4: a run whose queue task ended without the executor's terminal write (a failed
//! terminal write, retries spent on nodes without the decision host, a task dead-lettered
//! after its workers died) is closed `failed` when it is read or counted, never left
//! `running` or `queued` for good.

use axum::http::StatusCode;
use oxy_api_decision::decision::store;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use serde_json::json;
use uuid::Uuid;

use super::harness::{poll, setup, start, started};
use crate::decision_lifecycle::seed;

const LOST: &str = "the worker lost this run";

/// End the run's queue task (`task_id` is the run id) with `status`.
async fn end_task(db: &DatabaseConnection, run_id: Uuid, status: &str) {
    let ended = db
        .execute_raw(Statement::from_string(
            db.get_database_backend(),
            format!(
                "UPDATE agentic_task_queue SET queue_status = '{status}' \
                 WHERE task_id = '{run_id}'"
            ),
        ))
        .await
        .expect("end the task");
    assert_eq!(ended.rows_affected(), 1, "the start route queued the task");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_dead_lettered_run_reads_failed() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    store::mark_running(&db, run_id).await.unwrap();
    let (_, json) = poll(&w, run_id).await;
    assert_eq!(
        json["run"]["status"], "running",
        "a live task's run is left alone"
    );

    end_task(&db, run_id, "dead").await;
    let (status, json) = poll(&w, run_id).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["run"]["status"], "failed", "{json}");
    assert_eq!(json["run"]["error"], LOST);
    let r = store::get_run(&db, run_id).await.unwrap().unwrap();
    assert_eq!(
        r.status, "failed",
        "closed in the row, not only in the view"
    );
    assert!(r.finished_at.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_lost_run_stops_counting_in_flight() {
    let (db, w) = setup().await;
    // SAFETY: nextest runs each test in its own process, before anything reads it.
    unsafe { std::env::set_var("OXY_DECISION_MAX_IN_FLIGHT_PER_WORKSPACE", "1") };
    let lost = started(&w, json!({ "mode": "optimize" })).await;
    let (status, json) = start(&w, seed::DECISION, json!({ "mode": "optimize" })).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{json}");

    // Its retries spent on nodes without the decision host: the row is still `queued`.
    end_task(&db, lost, "failed").await;
    let (status, json) = start(&w, seed::DECISION, json!({ "mode": "optimize" })).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let r = store::get_run(&db, lost).await.unwrap().unwrap();
    assert_eq!(
        (r.status.as_str(), r.error.as_deref()),
        ("failed", Some(LOST))
    );
}

/// Review Minor 4: the reason the queue recorded for the task (on its `agentic_runs` twin)
/// rides the close, after the fixed text; with none, the fixed text alone (above).
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_lost_run_carries_the_queues_reason() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    store::mark_running(&db, run_id).await.unwrap();
    db.execute_raw(Statement::from_string(
        db.get_database_backend(),
        format!(
            "UPDATE agentic_runs SET error_message = 'claimed 3 times; dead-lettered' \
             WHERE id = '{run_id}'"
        ),
    ))
    .await
    .expect("record the queue's reason");
    end_task(&db, run_id, "dead").await;
    let (_, json) = poll(&w, run_id).await;
    assert_eq!(
        json["run"]["error"],
        format!("{LOST}: claimed 3 times; dead-lettered"),
        "{json}"
    );
}
