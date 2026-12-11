//! The queue's crud and the `DurableTransport` against a real PostgreSQL
//! database: enqueue and claim, terminal writes, cancel, heartbeat and reap,
//! dead letters, the transport's assign/recv/cancel/outcome/heartbeat paths,
//! and the recovery requeue.
//!
//! These were agentic-runtime's `integration_tests`, which moved whole to
//! `oxy-airconductor-worker` with the worker (AC1 PR 2); they test this
//! crate, so they came here (AC1 PR 3). `crud` is the runtime's here (the run
//! rows these tasks hang off) and `queue_crud` this crate's, as they were.

use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::transport::{CoordinatorTransport, WorkerMessage, WorkerTransport};
use agentic_runtime::crud;
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::transport::DurableTransport;
use sea_orm::DatabaseConnection;
use serde_json::json;

/// The shared test database with the queue tables cleared, as each of these
/// cases assumes an empty queue at its start.
async fn test_db() -> Option<DatabaseConnection> {
    let db = crate::eviction_safety_test::test_db().await?;
    cleanup_queued_entries(&db).await;
    Some(db)
}

/// Reset the global task-queue tables so each queue test starts from a clean
/// slate. This integration binary shares ONE Postgres with the others
/// (a reused testcontainer locally / a single CI service) and outcome `recv`
/// is GLOBAL — so any row a prior test left behind (e.g. a
/// requeued/reaped task left `queued`) would be poached by the next test's
/// "claim my task" / "queue is empty" assertions. Called from `test_db()` so
/// every test gets the clean slate. The `serial-db` nextest group runs these DB
/// tests one at a time, so this unconditional delete can't race a concurrent
/// test. (The previous `created_at < now() - 30s` guard was insufficient:
/// serial tests run far less than 30s apart, so recent rows survived and
/// polluted the next test.)
async fn cleanup_queued_entries(db: &DatabaseConnection) {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    for sql in [
        "DELETE FROM agentic_task_queue",
        "DELETE FROM agentic_task_outcomes",
    ] {
        db.execute_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            sql.to_string(),
        ))
        .await
        .expect("cleanup_queued_entries failed");
    }
}

/// Generate a unique run ID for test isolation.
fn test_run_id() -> String {
    format!("test-{}", uuid::Uuid::new_v4())
}

/// Helper: create a parent run and enqueue a task for it. The clean slate is
/// established once per test in `test_db()`, so this just enqueues — letting a
/// single test enqueue multiple coexisting tasks without wiping the earlier ones.
async fn enqueue_test_task(db: &DatabaseConnection) -> (String, String) {
    let run_id = test_run_id();
    let task_id = run_id.clone(); // root tasks share run_id as task_id

    crud::insert_run(
        db,
        &run_id,
        "test question",
        None,
        "analytics",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .expect("insert_run failed");

    let spec = TaskSpec::Agent {
        agent_id: "test_agent".into(),
        question: "test question".into(),
        extra: None,
    };

    queue_crud::enqueue_task(
        db,
        &task_id,
        &run_id,
        None,
        &spec,
        None,
        agentic_core::airconductor::TaskScope::Global,
    )
    .await
    .expect("enqueue_task failed");

    (task_id, run_id)
}

#[tokio::test]
async fn test_enqueue_and_claim_task() {
    let Some(db) = test_db().await else {
        return;
    };
    let (task_id, _run_id) = enqueue_test_task(&db).await;

    // Verify it was enqueued.
    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .expect("get_queue_entry failed")
        .expect("queue entry not found");
    assert_eq!(entry.queue_status, "queued");

    let claimed = queue_crud::claim_task_under_root(&db, "worker-1", &task_id)
        .await
        .expect("claim_task_under_root failed")
        .expect("no task to claim");
    assert_eq!(claimed.task_id, task_id);

    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "claimed");
    assert_eq!(entry.worker_id.as_deref(), Some("worker-1"));
    assert_eq!(entry.claim_count, 1);

    let nothing = queue_crud::claim_task_under_root(&db, "worker-2", &task_id)
        .await
        .expect("claim_task_under_root failed");
    assert!(nothing.is_none());
}

#[tokio::test]
async fn test_complete_and_fail_task() {
    let Some(db) = test_db().await else {
        return;
    };

    let (task_id_1, _) = enqueue_test_task(&db).await;
    queue_crud::claim_task_under_root(&db, "w1", &task_id_1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        queue_crud::complete_queue_task(&db, &task_id_1, "w1", None)
            .await
            .expect("complete_queue_task failed"),
        agentic_core::airconductor::TerminalWrite::Stamped,
        "the claim holder's completion must land"
    );
    let entry = queue_crud::get_queue_entry(&db, &task_id_1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "completed");

    // Test fail.
    let (task_id_2, _) = enqueue_test_task(&db).await;
    queue_crud::claim_task_under_root(&db, "w1", &task_id_2)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        queue_crud::fail_queue_task(&db, &task_id_2, "w1", None)
            .await
            .expect("fail_queue_task failed"),
        agentic_core::airconductor::TerminalWrite::Stamped,
        "the claim holder's failure must land"
    );
    let entry = queue_crud::get_queue_entry(&db, &task_id_2)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "failed");
}

#[tokio::test]
async fn test_cancel_queued_task() {
    let Some(db) = test_db().await else {
        return;
    };
    let (task_id, _) = enqueue_test_task(&db).await;

    queue_crud::cancel_queued_task(&db, &task_id)
        .await
        .expect("cancel_queued_task failed");

    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "cancelled");

    // Cancelled tasks should not be claimable.
    let nothing = queue_crud::claim_task_under_root(&db, "w1", &task_id)
        .await
        .unwrap();
    assert!(nothing.is_none());
}

#[tokio::test]
async fn test_heartbeat_and_reap() {
    let Some(db) = test_db().await else {
        return;
    };
    let (task_id, _) = enqueue_test_task(&db).await;

    queue_crud::claim_task_under_root(&db, "w1", &task_id)
        .await
        .unwrap()
        .unwrap();

    // Heartbeat should update last_heartbeat. Keyed on the claiming worker —
    // a heartbeat may only stamp a row its own worker still holds.
    let stamped = queue_crud::update_queue_heartbeat(&db, &task_id, "w1", None)
        .await
        .expect("update_queue_heartbeat failed");
    assert!(stamped, "the claim holder's heartbeat must stamp the row");

    // A heartbeat from anyone else must not touch it.
    let stolen = queue_crud::update_queue_heartbeat(&db, &task_id, "someone-else", None)
        .await
        .expect("update_queue_heartbeat failed");
    assert!(
        !stolen,
        "a heartbeat must never stamp a row held by another worker"
    );

    // Backdate last_heartbeat to simulate stale worker.
    use oxy_airconductor::entity::task_queue;
    use sea_orm::{EntityTrait, Set};
    let mut active: task_queue::ActiveModel = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap()
        .into();
    active.last_heartbeat = Set(Some(
        chrono::Utc::now().fixed_offset() - chrono::Duration::seconds(120),
    ));
    task_queue::Entity::update(active).exec(&db).await.unwrap();

    // Reap stale tasks → should re-queue.
    let reaped = queue_crud::reap_stale_tasks(&db, &crate::dead_letter_ports())
        .await
        .expect("reap failed");
    assert_eq!(reaped.requeued, 1);
    assert_eq!(reaped.dead_lettered, 0);

    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "queued");
    assert!(entry.worker_id.is_none());

    let claimed = queue_crud::claim_task_under_root(&db, "w2", &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.claim_count, 2);
}

#[tokio::test]
async fn test_dead_letter_after_max_claims() {
    let Some(db) = test_db().await else {
        return;
    };
    let (task_id, _) = enqueue_test_task(&db).await;

    // Claim and reap repeatedly until max_claims (default 3).
    for i in 0..3 {
        queue_crud::claim_task_under_root(&db, &format!("w{i}"), &task_id)
            .await
            .unwrap()
            .unwrap();

        // Backdate heartbeat to simulate stale.
        use oxy_airconductor::entity::task_queue;
        use sea_orm::{EntityTrait, Set};
        let mut active: task_queue::ActiveModel = queue_crud::get_queue_entry(&db, &task_id)
            .await
            .unwrap()
            .unwrap()
            .into();
        active.last_heartbeat = Set(Some(
            chrono::Utc::now().fixed_offset() - chrono::Duration::seconds(120),
        ));
        task_queue::Entity::update(active).exec(&db).await.unwrap();

        queue_crud::reap_stale_tasks(&db, &crate::dead_letter_ports())
            .await
            .unwrap();
    }

    // After 3 claims + reaps, should be dead.
    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "dead");

    // Dead tasks should not be claimable.
    let nothing = queue_crud::claim_task_under_root(&db, "w-final", &task_id)
        .await
        .unwrap();
    assert!(nothing.is_none());
}

// ── DurableTransport tests ─────────────────────────────────────────────────

/// Helper: create a DurableTransport and a parent run for testing.
/// Cleans up stale queued entries first to avoid cross-test interference.
async fn setup_durable_transport(
    db: &DatabaseConnection,
) -> (std::sync::Arc<DurableTransport>, String) {
    cleanup_queued_entries(db).await;
    let run_id = test_run_id();
    crud::insert_run(
        db,
        &run_id,
        "durable test",
        None,
        "analytics",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .unwrap();
    // Scoped to the run, as every production worker's transport is: an
    // unscoped `DurableTransport` claims nothing.
    let transport =
        DurableTransport::new_scoped(db.clone(), run_id.clone(), &crate::dead_letter_ports());
    (transport, run_id)
}

fn test_assignment(task_id: &str, run_id: &str) -> TaskAssignment {
    TaskAssignment {
        task_id: task_id.to_string(),
        parent_task_id: None,
        run_id: run_id.to_string(),
        spec: TaskSpec::Agent {
            agent_id: "test_agent".into(),
            question: "test question".into(),
            extra: None,
        },
        policy: None,
        claim_epoch: agentic_core::NO_CLAIM,
    }
}

#[tokio::test]
async fn test_durable_transport_assign_and_recv() {
    let Some(db) = test_db().await else {
        return;
    };
    let (transport, run_id) = setup_durable_transport(&db).await;
    let task_id = run_id.clone();

    let assignment = test_assignment(&task_id, &run_id);
    CoordinatorTransport::assign(transport.as_ref(), assignment)
        .await
        .unwrap();

    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "queued");

    let received = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        WorkerTransport::recv_assignment(transport.as_ref()),
    )
    .await
    .expect("recv_assignment timed out")
    .expect("no assignment");

    assert_eq!(received.task_id, task_id);
    assert_eq!(received.run_id, run_id);

    // After claim, queue status should be "claimed".
    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "claimed");
}

#[tokio::test]
async fn test_durable_transport_cancel() {
    let Some(db) = test_db().await else {
        return;
    };
    let (transport, run_id) = setup_durable_transport(&db).await;
    let task_id = run_id.clone();

    // Assign then cancel.
    let assignment = test_assignment(&task_id, &run_id);
    CoordinatorTransport::assign(transport.as_ref(), assignment)
        .await
        .unwrap();
    CoordinatorTransport::cancel(transport.as_ref(), &task_id)
        .await
        .unwrap();

    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "cancelled");
}

#[tokio::test]
async fn test_durable_transport_worker_outcome_updates_queue() {
    let Some(db) = test_db().await else {
        return;
    };
    let (transport, run_id) = setup_durable_transport(&db).await;
    let task_id = run_id.clone();

    let assignment = test_assignment(&task_id, &run_id);
    CoordinatorTransport::assign(transport.as_ref(), assignment)
        .await
        .unwrap();
    let _received = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        WorkerTransport::recv_assignment(transport.as_ref()),
    )
    .await
    .unwrap()
    .unwrap();

    WorkerTransport::send(
        transport.as_ref(),
        WorkerMessage::Outcome {
            task_id: task_id.clone(),
            outcome: TaskOutcome::Done {
                answer: "42".into(),
                metadata: None,
            },
            claim_epoch: agentic_core::NO_CLAIM,
        },
    )
    .await
    .unwrap();

    // Coordinator receives the outcome.
    let msg = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        CoordinatorTransport::recv(transport.as_ref()),
    )
    .await
    .expect("recv timed out")
    .expect("no message");
    assert!(matches!(msg, WorkerMessage::Outcome { .. }));

    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "completed");
}

#[tokio::test]
async fn test_durable_transport_events_pass_through() {
    let Some(db) = test_db().await else {
        return;
    };
    let (transport, run_id) = setup_durable_transport(&db).await;
    let task_id = run_id.clone();

    let assignment = test_assignment(&task_id, &run_id);
    CoordinatorTransport::assign(transport.as_ref(), assignment)
        .await
        .unwrap();
    let _received = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        WorkerTransport::recv_assignment(transport.as_ref()),
    )
    .await
    .unwrap()
    .unwrap();

    // Worker sends an event (not an outcome).
    WorkerTransport::send(
        transport.as_ref(),
        WorkerMessage::Event {
            task_id: task_id.clone(),
            event_type: "step_start".into(),
            payload: json!({"state": "clarifying"}),
        },
    )
    .await
    .unwrap();

    // Coordinator receives the event. Queue status should still be claimed.
    let msg = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        CoordinatorTransport::recv(transport.as_ref()),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(matches!(msg, WorkerMessage::Event { .. }));

    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "claimed");
}

// ── Heartbeat + Reaper tests ───────────────────────────────────────────────

#[tokio::test]
async fn test_durable_transport_heartbeat() {
    let Some(db) = test_db().await else {
        return;
    };
    let (transport, run_id) = setup_durable_transport(&db).await;
    let task_id = run_id.clone();

    let assignment = test_assignment(&task_id, &run_id);
    CoordinatorTransport::assign(transport.as_ref(), assignment)
        .await
        .unwrap();
    let received = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        WorkerTransport::recv_assignment(transport.as_ref()),
    )
    .await
    .unwrap()
    .unwrap();

    let entry_before = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    let hb_before = entry_before.last_heartbeat.unwrap();

    // Wait a moment then heartbeat via the WorkerTransport trait method.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    WorkerTransport::heartbeat(transport.as_ref(), &task_id, received.claim_epoch)
        .await
        .unwrap();

    let entry_after = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    let hb_after = entry_after.last_heartbeat.unwrap();
    assert!(hb_after > hb_before);
}

#[tokio::test]
async fn test_durable_transport_reaper_requeues_stale() {
    let Some(db) = test_db().await else {
        return;
    };
    let (transport, run_id) = setup_durable_transport(&db).await;
    let task_id = run_id.clone();

    let assignment = test_assignment(&task_id, &run_id);
    CoordinatorTransport::assign(transport.as_ref(), assignment)
        .await
        .unwrap();
    let _received = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        WorkerTransport::recv_assignment(transport.as_ref()),
    )
    .await
    .unwrap()
    .unwrap();

    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "claimed");

    // Backdate the heartbeat to simulate a stale worker.
    use oxy_airconductor::entity::task_queue;
    use sea_orm::{EntityTrait, Set};
    let mut active: task_queue::ActiveModel = entry.into();
    active.last_heartbeat = Set(Some(
        chrono::Utc::now().fixed_offset() - chrono::Duration::seconds(120),
    ));
    task_queue::Entity::update(active).exec(&db).await.unwrap();

    let reaped = transport.run_reaper().await;
    assert_eq!(reaped.requeued, 1);
    assert_eq!(reaped.dead_lettered, 0);

    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "queued");
}

// ── Recovery re-enqueue tests ──────────────────────────────────────────────

#[tokio::test]
async fn test_requeue_task_upserts_existing_entry() {
    let Some(db) = test_db().await else {
        return;
    };
    let (task_id, _run_id) = enqueue_test_task(&db).await;

    // Claim the task (simulates worker picking it up).
    let claimed = queue_crud::claim_task_under_root(&db, "worker-1", &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.task_id, task_id);

    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "claimed");
    assert_eq!(entry.claim_count, 1);

    // Re-enqueue using requeue_task (upsert). This should reset the row
    // instead of failing with a PK violation.
    let new_spec = TaskSpec::Agent {
        agent_id: "__builder__".into(),
        question: "rebuild semantic model".into(),
        extra: None,
    };
    queue_crud::requeue_task(&db, &task_id, &new_spec)
        .await
        .expect("requeue_task should not fail with PK violation");

    // Verify the entry is back to queued with reset counters.
    let entry = queue_crud::get_queue_entry(&db, &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.queue_status, "queued");
    assert_eq!(entry.claim_count, 0);
    assert!(entry.worker_id.is_none());
    assert!(entry.last_heartbeat.is_none());

    // Verify the spec was updated.
    let spec: TaskSpec = serde_json::from_value(entry.spec).unwrap();
    match spec {
        TaskSpec::Agent { agent_id, .. } => assert_eq!(agent_id, "__builder__"),
        _ => panic!("expected Agent spec"),
    }

    // The re-queued task should be claimable.
    let reclaimed = queue_crud::claim_task_under_root(&db, "worker-2", &task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reclaimed.task_id, task_id);
}
