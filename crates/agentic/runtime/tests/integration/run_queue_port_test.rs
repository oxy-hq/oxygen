//! `DurableRunQueue` queues a run's root task through the kernel `TaskQueue`
//! port it is handed (AC1 prep), not through the queue's crud.
//!
//! The rows are the ones the direct `enqueue_task` wrote: a `queued` root task
//! on the global queue whose id is the run id. A failed enqueue answers the
//! error the direct call did: its source is still a `DbErr`, which the callers
//! downcast, and its text is unchanged.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(run_queue_port_test)'

use std::sync::Arc;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_core::run_queue::{NewRootRun, RequeuedRoot, RunQueue};
use agentic_core::task_queue::{DedupeKey, Enqueued};
use agentic_runtime::crud;
use agentic_runtime::run_queue::DurableRunQueue;
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{DbErr, TransactionTrait};

use super::db_support::test_db;

fn runs() -> DurableRunQueue {
    DurableRunQueue::new(Arc::new(DurableTaskQueue))
}

fn spec() -> TaskSpec {
    TaskSpec::Custom {
        kind: "k".into(),
        payload: serde_json::Value::Null,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn submit_root_writes_the_run_and_its_global_root_task() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let id = uuid::Uuid::new_v4().to_string();
    let txn = db.begin().await.unwrap();
    let run = NewRootRun {
        run_id: id.clone(),
        workspace_id: uuid::Uuid::nil(),
        name: "q".into(),
        source_type: "analytics".into(),
        metadata: None,
        spec: spec(),
        policy: None,
    };
    runs().submit_root(&txn, run).await.expect("submit");
    txn.commit().await.unwrap();

    assert!(crud::get_run(&db, &id).await.unwrap().is_some());
    let entry = queue_crud::get_queue_entry(&db, &id)
        .await
        .unwrap()
        .expect("root");
    assert_eq!(entry.run_id, id);
    assert_eq!(entry.parent_task_id, None);
    assert_eq!(entry.queue_status, "queued");
    assert!(!entry.scope_owned);

    let txn = db.begin().await.unwrap();
    assert_eq!(runs().cancel_queued(&txn, &id).await.unwrap(), 1);
    txn.commit().await.unwrap();
    let entry = queue_crud::get_queue_entry(&db, &id)
        .await
        .unwrap()
        .expect("root");
    assert_eq!(entry.queue_status, "cancelled");
}

/// A root task for a run with no row breaks the queue's foreign key: the
/// port answers the `DbErr` the direct call answered, unwrapped.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_enqueue_answers_the_direct_calls_db_err() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let id = uuid::Uuid::new_v4().to_string();

    let txn = db.begin().await.unwrap();
    let direct = queue_crud::enqueue_task(&txn, &id, &id, None, &spec(), None, TaskScope::Global)
        .await
        .expect_err("no run row");
    txn.rollback().await.unwrap();

    let txn = db.begin().await.unwrap();
    let root = RequeuedRoot {
        run_id: id.clone(),
        spec: spec(),
        policy: None,
    };
    let err = runs()
        .resubmit_root(&txn, root)
        .await
        .expect_err("no run row");
    txn.rollback().await.unwrap();

    assert_eq!(err.run_id, id);
    assert_eq!(
        err.to_string(),
        format!("could not queue run {id}: {direct}")
    );
    let source = err.source.downcast::<DbErr>().expect("a DbErr source");
    assert_eq!(source.to_string(), direct.to_string());
}

fn new_run(id: &str, spec: TaskSpec) -> NewRootRun {
    NewRootRun {
        run_id: id.to_string(),
        workspace_id: uuid::Uuid::nil(),
        name: "once".into(),
        source_type: "analytics".into(),
        metadata: None,
        spec,
        policy: None,
    }
}

/// A key unique to one test, so reruns against a shared database never join
/// a task an earlier run left live.
fn once_spec(tag: &str) -> (TaskSpec, DedupeKey) {
    let spec = spec();
    let key = DedupeKey::for_spec(&spec, &[tag]);
    (spec, key)
}

async fn submit_once_committed(
    db: &sea_orm::DatabaseConnection,
    id: &str,
    key: &DedupeKey,
) -> Enqueued {
    let (spec, _) = once_spec("unused");
    let txn = db.begin().await.unwrap();
    let out = runs()
        .submit_root_once(&txn, new_run(id, spec), key)
        .await
        .expect("submit once");
    txn.commit().await.unwrap();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn submit_root_once_queues_then_joins() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let first = uuid::Uuid::new_v4().to_string();
    let second = uuid::Uuid::new_v4().to_string();
    let (_, key) = once_spec(&uuid::Uuid::new_v4().to_string());

    assert_eq!(
        submit_once_committed(&db, &first, &key).await,
        Enqueued::Queued
    );
    assert_eq!(
        submit_once_committed(&db, &second, &key).await,
        Enqueued::Joined {
            task_id: first.clone(),
            run_id: first.clone()
        }
    );
    assert!(
        queue_crud::get_queue_entry(&db, &first)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        queue_crud::get_queue_entry(&db, &second)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_joined_submit_leaves_no_run_row() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let first = uuid::Uuid::new_v4().to_string();
    let second = uuid::Uuid::new_v4().to_string();
    let (_, key) = once_spec(&uuid::Uuid::new_v4().to_string());

    let _ = submit_once_committed(&db, &first, &key).await;
    let _ = submit_once_committed(&db, &second, &key).await;

    assert!(crud::get_run(&db, &first).await.unwrap().is_some());
    assert!(crud::get_run(&db, &second).await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_for_another_kind_is_refused() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let id = uuid::Uuid::new_v4().to_string();
    let other = TaskSpec::Custom {
        kind: "some_other_kind".into(),
        payload: serde_json::Value::Null,
    };
    let key = DedupeKey::for_spec(&other, &["x"]);

    let txn = db.begin().await.unwrap();
    let err = runs()
        .submit_root_once(&txn, new_run(&id, spec()), &key)
        .await
        .expect_err("another kind's key");
    // A caller that logs the refusal and commits anyway keeps no run row.
    txn.commit().await.unwrap();

    assert_eq!(err.run_id, id);
    assert!(err.to_string().contains("another kind"), "{err}");
    assert!(crud::get_run(&db, &id).await.unwrap().is_none());
}
