//! The batch event read the coordinator's run tree uses (`get_all_events_for_runs`) hands
//! back when each event was written, so the run page can time phases on the wall clock.

use std::time::Duration;

use agentic_runtime::crud;
use serde_json::json;

use crate::integration_tests::test_db;

#[tokio::test]
async fn events_for_runs_carry_the_time_each_was_written() {
    let Some(db) = test_db().await else {
        return;
    };
    let run_id = format!("test-{}", uuid::Uuid::new_v4());
    crud::insert_run(
        &db,
        &run_id,
        "toast orders",
        None,
        "airway",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .expect("insert_run failed");
    crud::insert_event(
        &db,
        &run_id,
        0,
        "extract_started",
        &json!({ "table": "orders" }),
        0,
    )
    .await
    .expect("insert_event failed");
    tokio::time::sleep(Duration::from_millis(50)).await;
    crud::insert_event(
        &db,
        &run_id,
        1,
        "extract_completed",
        &json!({ "table": "orders" }),
        0,
    )
    .await
    .expect("insert_event failed");

    let mut by_run = crud::get_all_events_for_runs(&db, std::slice::from_ref(&run_id))
        .await
        .expect("get_all_events_for_runs failed");
    let events = by_run.remove(&run_id).expect("no events for the run");

    assert_eq!(events.iter().map(|e| e.seq).collect::<Vec<_>>(), [0, 1]);
    let gap = events[1].created_at - events[0].created_at;
    assert!(
        gap >= chrono::Duration::milliseconds(50),
        "written {gap} apart"
    );
}
