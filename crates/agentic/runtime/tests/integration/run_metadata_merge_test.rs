//! `merge_run_metadata` adds keys to a run's metadata and keeps the rest:
//! the queued chat path stamps `runtime: react` on a row its handler wrote.
//!
//! Run:
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(run_metadata_merge)'

use agentic_runtime::crud;
use serde_json::json;

use crate::db_support::test_db;

#[tokio::test]
async fn merge_keeps_existing_keys_and_fills_a_null_column() {
    let Some(db) = test_db().await else {
        return;
    };
    let kept = format!("test-{}", uuid::Uuid::new_v4());
    let meta = json!({ "agent_id": "a.agentic.yml", "runtime": "fsm" });
    crud::insert_run(
        &db,
        &kept,
        "Q",
        None,
        "analytics",
        Some(meta),
        uuid::Uuid::nil(),
    )
    .await
    .unwrap();
    let empty = format!("test-{}", uuid::Uuid::new_v4());
    crud::insert_run(&db, &empty, "Q", None, "analytics", None, uuid::Uuid::nil())
        .await
        .unwrap();

    for id in [&kept, &empty] {
        crud::merge_run_metadata(&db, id, json!({ "runtime": "react" }))
            .await
            .unwrap();
    }

    let read = |id: String| {
        let db = db.clone();
        async move { crud::get_run(&db, &id).await.unwrap().unwrap().metadata }
    };
    assert_eq!(
        read(kept).await,
        Some(json!({ "agent_id": "a.agentic.yml", "runtime": "react" }))
    );
    assert_eq!(read(empty).await, Some(json!({ "runtime": "react" })));
}

/// `merge_task_metadata` is how an isolated run's executor keeps its report
/// on a run that fails: the merge keeps the keys already there, fills an
/// empty column, and the failure that follows leaves it all in place.
#[tokio::test]
async fn task_metadata_merge_survives_the_failure_that_follows() {
    let Some(db) = test_db().await else {
        return;
    };
    let kept = format!("test-{}", uuid::Uuid::new_v4());
    let empty = format!("test-{}", uuid::Uuid::new_v4());
    for id in [&kept, &empty] {
        crud::insert_run(
            &db,
            id,
            "Q",
            None,
            "isolation_agent",
            None,
            uuid::Uuid::nil(),
        )
        .await
        .unwrap();
    }
    crud::update_task_status(
        &db,
        &kept,
        "running",
        Some(json!({ "spec": "s", "exit": 1 })),
    )
    .await
    .unwrap();

    for id in [&kept, &empty] {
        crud::merge_task_metadata(&db, id, json!({ "exit": { "kind": "timed_out" } }))
            .await
            .unwrap();
        crud::update_run_failed(&db, id, "the agent did not exit 0")
            .await
            .unwrap();
    }

    let read = |id: String| {
        let db = db.clone();
        async move {
            let run = crud::get_run(&db, &id).await.unwrap().unwrap();
            (run.task_status, run.task_metadata)
        }
    };
    assert_eq!(
        read(kept).await,
        (
            Some("failed".to_string()),
            Some(json!({ "spec": "s", "exit": { "kind": "timed_out" } }))
        )
    );
    assert_eq!(
        read(empty).await,
        (
            Some("failed".to_string()),
            Some(json!({ "exit": { "kind": "timed_out" } }))
        )
    );
}
