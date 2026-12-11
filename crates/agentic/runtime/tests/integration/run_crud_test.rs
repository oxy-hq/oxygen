//! The run row's own writes against a real PostgreSQL database: insert, the
//! lifecycle transitions, events, suspensions, the stale-run cleanup, the
//! driver lease and the cancel flag.
//!
//! These were `integration_tests`'s, which moved to `oxy-airconductor-worker`
//! with the worker (AC1 PR 2); they test this crate's `crud`, so they came
//! back (AC1 PR 3). The driver-lease rungs seed queue rows through
//! `oxy-airconductor`, a dev-dependency.

use agentic_core::delegation::TaskSpec;
use agentic_runtime::crud;
use oxy_airconductor::crud as queue_crud;
use serde_json::json;

use crate::db_support::test_db;

/// Generate a unique run ID for test isolation.
fn test_run_id() -> String {
    format!("test-{}", uuid::Uuid::new_v4())
}

// ── CRUD round-trip tests ───────────────────────────────────────────────────

#[tokio::test]
async fn test_insert_and_get_run() {
    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();

    crud::insert_run(
        &db,
        &run_id,
        "What is the revenue?",
        None,
        "analytics",
        Some(json!({ "agent_id": "test_agent" })),
        uuid::Uuid::nil(),
    )
    .await
    .expect("insert_run failed");

    let run = crud::get_run(&db, &run_id)
        .await
        .expect("get_run failed")
        .expect("run not found");

    assert_eq!(run.id, run_id);
    assert_eq!(run.question, "What is the revenue?");
    assert_eq!(
        crud::user_facing_status(run.task_status.as_deref()),
        "running"
    );
    assert_eq!(run.source_type.as_deref(), Some("analytics"));
    assert!(run.answer.is_none());
}

#[tokio::test]
async fn test_update_run_lifecycle() {
    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();

    crud::insert_run(
        &db,
        &run_id,
        "Q",
        None,
        "analytics",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .unwrap();

    // running → suspended
    crud::update_run_suspended(&db, &run_id).await.unwrap();
    let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    assert_eq!(
        crud::user_facing_status(run.task_status.as_deref()),
        "suspended"
    );

    // suspended → running
    crud::update_run_running(&db, &run_id).await.unwrap();
    let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    assert_eq!(
        crud::user_facing_status(run.task_status.as_deref()),
        "running"
    );

    // running → done
    crud::update_run_done(&db, &run_id, "42", None)
        .await
        .unwrap();
    let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    assert_eq!(crud::user_facing_status(run.task_status.as_deref()), "done");
    assert_eq!(run.answer.as_deref(), Some("42"));
}

#[tokio::test]
async fn test_update_run_failed() {
    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();

    crud::insert_run(&db, &run_id, "Q", None, "builder", None, uuid::Uuid::nil())
        .await
        .unwrap();

    crud::update_run_failed(&db, &run_id, "something broke")
        .await
        .unwrap();
    let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    assert_eq!(
        crud::user_facing_status(run.task_status.as_deref()),
        "failed"
    );
    assert_eq!(run.error_message.as_deref(), Some("something broke"));
}

#[tokio::test]
async fn test_batch_insert_and_get_events() {
    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();

    crud::insert_run(
        &db,
        &run_id,
        "Q",
        None,
        "analytics",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .unwrap();

    let events = vec![
        (
            0,
            "state_enter".to_string(),
            json!({"state": "clarifying", "revision": 0, "trace_id": "t"}).to_string(),
            0,
        ),
        (
            1,
            "llm_token".to_string(),
            json!({"token": "hello"}).to_string(),
            0,
        ),
        (
            2,
            "done".to_string(),
            json!({"answer": "42", "trace_id": "t"}).to_string(),
            0,
        ),
    ];
    crud::batch_insert_events(&db, &run_id, &events)
        .await
        .unwrap();

    let rows = crud::get_events_after(&db, &run_id, -1).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].event_type, "state_enter");
    assert_eq!(rows[1].event_type, "llm_token");
    assert_eq!(rows[2].event_type, "done");

    let max_seq = crud::get_max_seq(&db, &run_id).await.unwrap();
    assert_eq!(max_seq, 2);

    let rows = crud::get_events_after(&db, &run_id, 0).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].seq, 1);
}

#[tokio::test]
async fn test_suspension_round_trip() {
    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();

    crud::insert_run(
        &db,
        &run_id,
        "Q",
        None,
        "analytics",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .unwrap();

    let resume_data = agentic_core::human_input::SuspendedRunData {
        from_state: "clarifying".to_string(),
        original_input: "Q".to_string(),
        trace_id: "t".to_string(),
        stage_data: serde_json::Value::Null,
        question: "which metric?".to_string(),
        suggestions: vec!["revenue".to_string()],
    };
    crud::upsert_suspension(
        &db,
        &run_id,
        "which metric?",
        &["revenue".into()],
        &resume_data,
    )
    .await
    .unwrap();

    let loaded = crud::get_suspension(&db, &run_id)
        .await
        .unwrap()
        .expect("suspension not found");
    assert_eq!(loaded.question, "which metric?");
}

#[tokio::test]
async fn test_cleanup_stale_runs() {
    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();

    crud::insert_run(
        &db,
        &run_id,
        "Q",
        None,
        "analytics",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .unwrap();
    // Run is "running" — cleanup should mark it failed.
    let count = crud::cleanup_stale_runs(&db).await.unwrap();
    assert!(count >= 1);

    let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    assert_eq!(
        crud::user_facing_status(run.task_status.as_deref()),
        "failed"
    );
}

/// Driver lease: CAS acquire/renew, contention rejection, stale-takeover,
/// the recovery-selection gate, scoped release, and terminal auto-clear.
#[tokio::test]
async fn test_driver_lease() {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();
    crud::insert_run(
        &db,
        &run_id,
        "Q",
        None,
        "analytics",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .expect("insert_run");

    // Acquire, then idempotent re-acquire by the same driver.
    assert!(
        crud::try_acquire_driver(&db, &run_id, "drv-A")
            .await
            .unwrap()
    );
    assert!(
        crud::try_acquire_driver(&db, &run_id, "drv-A")
            .await
            .unwrap()
    );
    // A different driver is rejected while A's lease is fresh.
    assert!(
        !crud::try_acquire_driver(&db, &run_id, "drv-B")
            .await
            .unwrap()
    );

    // Heartbeat only succeeds for the lease holder.
    assert!(!crud::heartbeat_driver(&db, &run_id, "drv-B").await.unwrap());
    assert!(crud::heartbeat_driver(&db, &run_id, "drv-A").await.unwrap());

    // A fresh lease excludes the run from recovery selection (the F1 gate).
    let resumable = crud::get_resumable_root_runs(&db, None).await.unwrap();
    assert!(
        !resumable.iter().any(|r| r.id == run_id),
        "run with a live lease must not be resumable"
    );

    // Age A's heartbeat past the TTL → B can steal it, and the run becomes
    // resumable again.
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_runs SET driver_heartbeat_at = now() - make_interval(secs => $1) \
         WHERE id = $2",
        [
            (agentic_runtime::crud::DRIVER_LEASE_TTL_SECS as i32 + 60).into(),
            run_id.clone().into(),
        ],
    ))
    .await
    .unwrap();
    let resumable = crud::get_resumable_root_runs(&db, None).await.unwrap();
    assert!(
        resumable.iter().any(|r| r.id == run_id),
        "run with a stale lease must be resumable"
    );
    assert!(
        crud::try_acquire_driver(&db, &run_id, "drv-B")
            .await
            .unwrap()
    );

    // A non-owner release is a no-op; the owner can release.
    crud::release_driver(&db, &run_id, "drv-A").await.unwrap();
    assert!(
        !crud::try_acquire_driver(&db, &run_id, "drv-C")
            .await
            .unwrap(),
        "drv-B still owns it, drv-A's release must not have cleared it"
    );
    crud::release_driver(&db, &run_id, "drv-B").await.unwrap();
    let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    assert!(run.driver_id.is_none(), "owner release clears the lease");

    // Terminal transition auto-clears any held lease.
    assert!(
        crud::try_acquire_driver(&db, &run_id, "drv-D")
            .await
            .unwrap()
    );
    crud::update_run_done(&db, &run_id, "ok", None)
        .await
        .expect("update_run_done");
    let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    assert!(
        run.driver_id.is_none() && run.driver_heartbeat_at.is_none(),
        "terminal transition clears the driver lease"
    );
}

/// Rung-2 acceptance proof (claim + lease layers).
///
///   1. The scoped path claims an interactive (`scope_owned`) task, so the
///      per-request coordinator never stalls. (That no other driver takes
///      the run is a property of the global selections, which skip
///      `scope_owned` rows — see `stuck_run_sweeper_test`.)
///   2. The driver-lease CAS rejects a second concurrent driver for the
///      same run, so two loops/replicas can't double-drive.
#[tokio::test]
async fn test_rung2_scoped_claim_and_single_driver() {
    let Some(db) = test_db().await else {
        return;
    };
    let run_scoped = test_run_id();

    // Queue rows FK to agentic_runs — seed the run row first.
    crud::insert_run(
        &db,
        &run_scoped,
        "Q",
        None,
        "workflow",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .expect("insert run_scoped");

    // An interactive run's root task (a per-request coordinator owns it).
    queue_crud::enqueue_task(
        &db,
        &run_scoped,
        &run_scoped,
        None,
        &TaskSpec::AutomationDecision {
            run_id: run_scoped.clone(),
            pending_child_answer: None,
        },
        None,
        agentic_core::airconductor::TaskScope::Scoped,
    )
    .await
    .expect("enqueue scoped");

    // (1) The scoped path claims the interactive task → the
    // per-request coordinator is not starved.
    let scoped = queue_crud::claim_task_under_root(&db, "scoped-coordinator", &run_scoped)
        .await
        .expect("claim_task_under_root")
        .expect("scoped worker must still claim its own task");
    assert_eq!(scoped.task_id, run_scoped);

    // (2) Driver-lease CAS rejects a concurrent second driver.
    let leased_run = test_run_id();
    crud::insert_run(
        &db,
        &leased_run,
        "Q",
        None,
        "workflow",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .expect("insert_run");
    assert!(
        crud::try_acquire_driver(&db, &leased_run, "driver-A")
            .await
            .unwrap(),
        "first driver acquires the lease"
    );
    assert!(
        !crud::try_acquire_driver(&db, &leased_run, "driver-B")
            .await
            .unwrap(),
        "a concurrent second driver must be rejected (no double-drive)"
    );
}

/// Rung-4 acceptance proof: kill a Global run's driver mid-flight, the
/// reaper re-queues its task, and the periodic loop becomes able to drive
/// it exactly once — with no partial-state corruption.
///
/// Deterministic at the data layer (no real coordinators / timing): the
/// rung-4 invariant is the composition of reaper + stranded-selection +
/// lease-CAS, each provable directly.
#[tokio::test]
async fn test_rung4_kill_and_recover() {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();
    crud::insert_run(&db, &run_id, "Q", None, "workflow", None, uuid::Uuid::nil())
        .await
        .expect("insert_run");
    // A scheduler-seeded / orphan Global root task.
    queue_crud::enqueue_task(
        &db,
        &run_id,
        &run_id,
        None,
        &TaskSpec::AutomationDecision {
            run_id: run_id.clone(),
            pending_child_answer: None,
        },
        None,
        agentic_core::airconductor::TaskScope::Global,
    )
    .await
    .expect("enqueue");

    // A driver claims it and takes the lease — then is hard-killed
    // (no further heartbeats).
    let claimed = queue_crud::claim_task_under_root(&db, "dead-worker", &run_id)
        .await
        .unwrap()
        .expect("the driver claims the Global task");
    assert_eq!(claimed.task_id, run_id);
    assert!(
        crud::try_acquire_driver(&db, &run_id, "dead-driver")
            .await
            .unwrap()
    );

    // Age everything past the relevant windows: queue heartbeat past the
    // visibility timeout, driver lease past its TTL, run past the grace.
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue \
         SET last_heartbeat = now() - make_interval(secs => 3600) \
         WHERE task_id = $1",
        [run_id.clone().into()],
    ))
    .await
    .unwrap();
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_runs \
         SET driver_heartbeat_at = now() - make_interval(secs => 3600), \
             updated_at = now() - make_interval(secs => 3600) \
         WHERE id = $1",
        [run_id.clone().into()],
    ))
    .await
    .unwrap();

    // Reaper re-queues the dead worker's task.
    queue_crud::reap_stale_tasks(&db, &crate::dead_letter_ports())
        .await
        .expect("reap");
    let entry = queue_crud::get_queue_entry(&db, &run_id)
        .await
        .unwrap()
        .expect("queue row still present");
    assert_eq!(entry.queue_status, "queued", "reaper must re-queue");
    assert!(entry.worker_id.is_none(), "reaper clears the dead worker");
    assert!(
        !entry.scope_owned,
        "scope_owned must be preserved across reaping"
    );

    // Rung-4 invariant: a reaper-requeued Global task (queued,
    // scope_owned=false) IS now stranded — the periodic loop will pick it
    // up. (Pre-fix this was excluded forever → nothing drove it.)
    let stuck = queue_crud::find_stuck_runs(&db, 30, None).await.unwrap();
    assert!(
        stuck.iter().any(|r| r.run_id == run_id),
        "a reaper-requeued Global run must be selectable by the periodic loop"
    );

    // Exactly-once: the dead driver's lease is stale, so a fresh driver
    // takes it — and a second concurrent driver is then rejected.
    assert!(
        crud::try_acquire_driver(&db, &run_id, "recovery-driver")
            .await
            .unwrap(),
        "fresh driver takes over the stale lease"
    );
    assert!(
        !crud::try_acquire_driver(&db, &run_id, "other-driver")
            .await
            .unwrap(),
        "no second driver while the recovery driver holds a fresh lease"
    );

    // No partial-state corruption: run still non-terminal, and the
    // recovered driver's scoped reconstruction reclaims the same task with
    // its original spec intact.
    let run = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    assert_eq!(run.task_status.as_deref(), Some("running"));
    let reclaimed = queue_crud::claim_task_under_root(&db, "recovery-coordinator", &run_id)
        .await
        .unwrap()
        .expect("scoped reconstruction reclaims the requeued task");
    assert_eq!(reclaimed.task_id, run_id);
    let spec: TaskSpec = serde_json::from_value(reclaimed.spec).unwrap();
    assert!(matches!(spec, TaskSpec::AutomationDecision { .. }));
}

/// §12 FU4a: the durable cross-process cancel flag — `request_cancel` is
/// idempotent (preserves the first timestamp) and `is_cancel_requested`
/// reflects it. This is the DB-observable signal the recovered/Global
/// run's cancel forwarder polls.
#[tokio::test]
async fn test_request_cancel_flag() {
    use sea_orm::{DatabaseBackend, FromQueryResult, Statement};

    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();
    crud::insert_run(&db, &run_id, "Q", None, "workflow", None, uuid::Uuid::nil())
        .await
        .expect("insert_run");

    assert!(
        !crud::is_cancel_requested(&db, &run_id).await.unwrap(),
        "fresh run has no cancel request"
    );

    crud::request_cancel(&db, &run_id).await.unwrap();
    assert!(crud::is_cancel_requested(&db, &run_id).await.unwrap());

    #[derive(FromQueryResult)]
    struct Ts {
        cancel_requested_at: Option<chrono::DateTime<chrono::FixedOffset>>,
    }
    let first = Ts::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT cancel_requested_at FROM agentic_runs WHERE id = $1",
        [run_id.clone().into()],
    ))
    .one(&db)
    .await
    .unwrap()
    .unwrap()
    .cancel_requested_at
    .expect("set");

    // Idempotent: a second request must not move the timestamp.
    crud::request_cancel(&db, &run_id).await.unwrap();
    let second = Ts::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT cancel_requested_at FROM agentic_runs WHERE id = $1",
        [run_id.clone().into()],
    ))
    .one(&db)
    .await
    .unwrap()
    .unwrap()
    .cancel_requested_at
    .expect("still set");
    assert_eq!(first, second, "request_cancel must be idempotent");

    // Unknown run → false, not an error.
    assert!(!crud::is_cancel_requested(&db, "no-such-run").await.unwrap());

    // Cleared on terminal transition (terminal nulls the lease; the
    // cancel flag is separate and intentionally NOT auto-cleared, so a
    // late observer still sees it — assert it persists through terminal).
    crud::update_run_done(&db, &run_id, "ok", None)
        .await
        .unwrap();
    assert!(
        crud::is_cancel_requested(&db, &run_id).await.unwrap(),
        "cancel flag persists across terminal (audit trail)"
    );
}
