//! `DurableRunStore::queue_state` reads the root task's entry through the
//! kernel `TaskQueue` port (domain AC1e-0c-2).
//!
//! For every status the queue writes it reports the stored string, as the
//! direct `get_queue_entry` read did. The one edge: a stored status no
//! `QueueStatus` names, which only a writer outside the queue's code could
//! store, is now an error where the raw read passed it through.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(run_store_queue_state_test)'

use std::sync::Arc;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_core::run_store::RunStore;
use agentic_core::task_queue::QueueStatus;
use agentic_runtime::crud;
use agentic_runtime::run_store::DurableRunStore;
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};

use super::integration_tests::test_db;

fn store() -> DurableRunStore {
    DurableRunStore::new(Arc::new(DurableTaskQueue))
}

async fn queued_root(db: &DatabaseConnection) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    crud::insert_run(db, &id, "q", None, "analytics", None, uuid::Uuid::nil())
        .await
        .expect("insert run");
    let spec = TaskSpec::Agent {
        agent_id: "a".into(),
        question: "q".into(),
        extra: None,
    };
    queue_crud::enqueue_task(db, &id, &id, None, &spec, None, TaskScope::Global)
        .await
        .expect("enqueue");
    id
}

async fn set_status(db: &DatabaseConnection, task_id: &str, status: &str) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue SET queue_status = $1 WHERE task_id = $2",
        [status.into(), task_id.into()],
    ))
    .await
    .expect("set status");
}

/// Every status the queue writes reads back as the direct read reports it.
#[tokio::test(flavor = "multi_thread")]
async fn every_queue_status_reads_as_the_direct_read() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let id = queued_root(&db).await;
    for status in QueueStatus::ALL {
        set_status(&db, &id, status.as_str()).await;
        let direct = queue_crud::get_queue_entry(&db, &id)
            .await
            .unwrap()
            .expect("queue row")
            .queue_status;
        let through_port = store()
            .queue_state(&db, &id)
            .await
            .expect("a known status reads")
            .expect("queue state")
            .queue_status;
        assert_eq!(through_port, direct, "{status:?}");
    }
    let none = store()
        .queue_state(&db, "no-such-run")
        .await
        .expect("a missing row is not an error");
    assert!(none.is_none());
}

/// A status no `QueueStatus` names is an error naming the task.
#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_queue_status_is_an_error() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let id = queued_root(&db).await;
    set_status(&db, &id, "paused").await;
    let err = store()
        .queue_state(&db, &id)
        .await
        .expect_err("an unknown status is refused");
    assert_eq!(err.run_id, id);
    assert!(
        err.source.to_string().contains("paused"),
        "the error names the stored status: {}",
        err.source
    );
}
