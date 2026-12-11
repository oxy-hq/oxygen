//! The queued-run reads and the undriven close read the queue entry through
//! the kernel `TaskQueue` port (domain AC1e-0c-2).
//!
//! For every status the queue writes, in both scopes, `started_on_the_queue`
//! and `held_by_the_queue` answer what the direct `get_queue_entry` read
//! answered. The edge: a stored status no `QueueStatus` names, which only a
//! writer outside the queue's code could store, is now unknown. The two reads
//! fail on it, and `close_if_undriven` leaves the run alone, as it does on any
//! failed lookup, where it used to close the run.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(queued_run_queue_port_test)'

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_core::task_queue::QueueStatus;
use agentic_runtime::crud;
use agentic_runtime::queued_answer::close_if_undriven;
use agentic_runtime::queued_run::{held_by_the_queue, started_on_the_queue};
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};

use super::integration_tests::test_db;

async fn queued_root(db: &DatabaseConnection, scope: TaskScope) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    crud::insert_run(db, &id, "q", None, "analytics", None, uuid::Uuid::nil())
        .await
        .expect("insert run");
    let spec = TaskSpec::Agent {
        agent_id: "a".into(),
        question: "q".into(),
        extra: None,
    };
    queue_crud::enqueue_task(db, &id, &id, None, &spec, None, scope)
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

/// What the two reads answered from the raw row, before the port.
async fn direct(db: &DatabaseConnection, run_id: &str) -> (bool, bool) {
    let entry = queue_crud::get_queue_entry(db, run_id).await.unwrap();
    let started = entry.as_ref().is_some_and(|e| !e.scope_owned);
    let held = entry
        .as_ref()
        .is_some_and(|e| !e.scope_owned && matches!(e.queue_status.as_str(), "queued" | "claimed"));
    (started, held)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_queued_run_reads_answer_as_the_direct_read() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    for scope in [TaskScope::Global, TaskScope::Scoped] {
        let id = queued_root(&db, scope).await;
        for status in QueueStatus::ALL {
            set_status(&db, &id, status.as_str()).await;
            let port = (
                started_on_the_queue(&db, &DurableTaskQueue, &id)
                    .await
                    .unwrap(),
                held_by_the_queue(&db, &DurableTaskQueue, &id)
                    .await
                    .unwrap(),
            );
            assert_eq!(port, direct(&db, &id).await, "{scope:?} {status:?}");
        }
    }
    let missing = uuid::Uuid::new_v4().to_string();
    assert!(
        !started_on_the_queue(&db, &DurableTaskQueue, &missing)
            .await
            .unwrap()
    );
    assert!(
        !held_by_the_queue(&db, &DurableTaskQueue, &missing)
            .await
            .unwrap()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_queue_status_fails_the_reads_and_closes_nothing() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let id = queued_root(&db, TaskScope::Global).await;
    set_status(&db, &id, "paused").await;

    assert!(
        started_on_the_queue(&db, &DurableTaskQueue, &id)
            .await
            .is_err()
    );
    assert!(
        held_by_the_queue(&db, &DurableTaskQueue, &id)
            .await
            .is_err()
    );

    let before = crud::get_run(&db, &id).await.unwrap().unwrap().task_status;
    let closed = close_if_undriven(&db, &DurableTaskQueue, &id, "cancelled by user")
        .await
        .expect("a failed lookup is not an error");
    assert!(!closed, "an unknown entry leaves the run to its driver");
    let after = crud::get_run(&db, &id).await.unwrap().unwrap().task_status;
    assert_eq!(after, before);
}
