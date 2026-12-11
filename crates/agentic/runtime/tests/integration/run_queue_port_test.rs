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
use agentic_runtime::crud;
use agentic_runtime::run_queue::DurableRunQueue;
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{DbErr, TransactionTrait};

use super::integration_tests::test_db;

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
