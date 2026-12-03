//! The run ledger writes what the direct calls write (domain AC0b).
//!
//! `DurableRunLedger` is the orchestrator's port over the functions it calls
//! today, so switching a call site to the port must change no row. Each test
//! drives the same sequence twice, once through the crud functions on one run
//! tree and once through the ledger on another, and compares what each left:
//! the run rows (status, metadata, answer, error) and the event logs. It also
//! reads each tree back through the ledger and compares that with the rows.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(run_ledger_test)'

use agentic_core::human_input::SuspendedRunData;
use agentic_core::run_ledger::{LedgerChildRun, LedgerEvent, LedgerSuspend, RunLedger, Transition};
use agentic_runtime::crud;
use agentic_runtime::run_ledger::DurableRunLedger;
use sea_orm::DatabaseConnection;
use serde_json::{Value, json};

use super::eviction_safety_test::test_db;

/// The columns a write can change, without its id or its clocks.
#[derive(Debug, PartialEq)]
struct Written {
    task_status: Option<String>,
    task_metadata: Option<Value>,
    answer: Option<String>,
    error_message: Option<String>,
    metadata: Option<Value>,
    events: Vec<(i64, String, Value, i32)>,
}

async fn written(db: &DatabaseConnection, run_id: &str) -> Written {
    let run = crud::get_run(db, run_id)
        .await
        .expect("read run")
        .expect("run exists");
    let events = crud::get_all_events(db, run_id)
        .await
        .expect("read events")
        .into_iter()
        .map(|e| (e.seq, e.event_type, e.payload, e.attempt))
        .collect();
    Written {
        task_status: run.task_status,
        task_metadata: run.task_metadata,
        answer: run.answer,
        error_message: run.error_message,
        metadata: run.metadata,
        events,
    }
}

/// A root with one child, as the coordinator leaves it before its writes.
async fn tree(db: &DatabaseConnection) -> (String, String) {
    let root = uuid::Uuid::new_v4().to_string();
    let child = format!("{root}.1");
    crud::insert_run(
        db,
        &root,
        "q",
        None,
        "analytics",
        Some(json!({ "keep": true })),
        uuid::Uuid::nil(),
    )
    .await
    .expect("insert root");
    crud::insert_child_run(db, &child, &root, "child q", "analytics", 0, None)
        .await
        .expect("insert child");
    (root, child)
}

fn ledger() -> DurableRunLedger {
    DurableRunLedger
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delegation_that_completes_writes_the_same_rows_either_way() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (direct_root, direct_child) = tree(&db).await;
    let (port_root, port_child) = tree(&db).await;
    let ledger = ledger();
    let delegating = json!({ "child_task_ids": ["x.1"], "failure_policy": "fail_fast" });
    let payload = json!({ "text": "thinking" });

    // Direct.
    crud::update_task_status(&db, &direct_child, "running", Some(json!({ "spec": 1 })))
        .await
        .unwrap();
    agentic_runtime::crud::update_task_status_merging_metadata(
        &db,
        &direct_root,
        "delegating",
        Some(delegating.clone()),
    )
    .await
    .unwrap();
    for seq in 1..=2 {
        crud::insert_event(&db, &direct_root, seq, "step", &payload, 0)
            .await
            .unwrap();
    }
    crud::update_run_done(&db, &direct_child, "42", Some(json!({ "rows": 3 })))
        .await
        .unwrap();
    crud::transition_run(&db, &direct_root, "done", None, Some("all done"), None)
        .await
        .unwrap();

    // Through the ledger.
    ledger
        .set_status(&db, &port_child, "running", Some(json!({ "spec": 1 })))
        .await
        .unwrap();
    ledger
        .set_status_merging_metadata(&db, &port_root, "delegating", Some(delegating.clone()))
        .await
        .unwrap();
    for seq in 1..=2 {
        ledger
            .append_event(
                &db,
                LedgerEvent {
                    run_id: &port_root,
                    seq,
                    event_type: "step",
                    payload: &payload,
                    attempt: 0,
                },
            )
            .await
            .unwrap();
    }
    ledger
        .mark_done(&db, &port_child, "42", Some(json!({ "rows": 3 })))
        .await
        .unwrap();
    ledger
        .transition(
            &db,
            &port_root,
            Transition {
                task_status: "done",
                answer: Some("all done"),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(
        written(&db, &port_root).await,
        written(&db, &direct_root).await
    );
    assert_eq!(
        written(&db, &port_child).await,
        written(&db, &direct_child).await
    );
    assert_eq!(
        ledger.max_event_seq(&db, &port_root).await.unwrap(),
        crud::get_max_seq(&db, &direct_root).await.unwrap()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_writes_the_same_row_either_way() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (direct_root, _) = tree(&db).await;
    let (port_root, _) = tree(&db).await;

    crud::update_run_failed(&db, &direct_root, "boom")
        .await
        .unwrap();
    ledger().mark_failed(&db, &port_root, "boom").await.unwrap();

    assert_eq!(
        written(&db, &port_root).await,
        written(&db, &direct_root).await
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tree_and_the_run_read_back_as_the_rows_hold_them() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (root, child) = tree(&db).await;
    let ledger = ledger();

    let mut read: Vec<_> = ledger.task_tree(&db, &root).await.unwrap();
    read.sort_by(|a, b| a.id.cmp(&b.id));
    let mut rows = crud::load_task_tree(&db, &root).await.unwrap();
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(
        read.iter()
            .map(|r| (
                r.id.clone(),
                r.parent_run_id.clone(),
                r.task_status.clone(),
                r.attempt
            ))
            .collect::<Vec<_>>(),
        rows.iter()
            .map(|r| (
                r.id.clone(),
                r.parent_run_id.clone(),
                r.task_status.clone(),
                r.attempt
            ))
            .collect::<Vec<_>>()
    );
    assert_eq!(read.len(), 2, "the root and its child");

    let one = ledger.run(&db, &child).await.unwrap().expect("child");
    assert_eq!(one.parent_run_id.as_deref(), Some(root.as_str()));
    assert!(ledger.run(&db, "no-such-run").await.unwrap().is_none());
    assert!(ledger.suspension(&db, &root).await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_to_a_missing_run_names_it() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let err = ledger()
        .set_status_merging_metadata(&db, "no-such-run", "delegating", Some(json!({})))
        .await
        .unwrap_err();
    assert_eq!(err.run_id, "no-such-run");
}

/// A delegation the coordinator records: a suspension with its checkpoint on
/// the parent, then a child row under it. Same rows either way, and the same
/// counter read back.
#[tokio::test(flavor = "multi_thread")]
async fn a_suspension_and_a_new_child_write_the_same_rows_either_way() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (direct_root, _) = tree(&db).await;
    let (port_root, _) = tree(&db).await;
    let ledger = ledger();
    let resume = SuspendedRunData {
        from_state: "clarifying".into(),
        original_input: "q".into(),
        trace_id: "t".into(),
        stage_data: json!({ "step": 2 }),
        question: "which?".into(),
        suggestions: vec!["a".into()],
    };
    let delegating = json!({ "child_task_ids": ["x.2"], "failure_policy": "fail_fast" });
    let suggestions = ["a".to_string()];
    let spec = json!({ "policy": null });

    // Direct.
    crud::suspend_with_data_txn(
        &db,
        &direct_root,
        "delegating",
        Some(delegating.clone()),
        "Delegation to x",
        &suggestions,
        &resume,
    )
    .await
    .unwrap();
    let direct_child = format!("{direct_root}.2");
    crud::insert_child_run(
        &db,
        &direct_child,
        &direct_root,
        "child",
        "analytics",
        0,
        Some(spec.clone()),
    )
    .await
    .unwrap();

    // Through the ledger.
    ledger
        .suspend(
            &db,
            LedgerSuspend {
                run_id: &port_root,
                task_status: "delegating",
                task_metadata: Some(delegating.clone()),
                prompt: "Delegation to x",
                suggestions: &suggestions,
                resume_data: &resume,
            },
        )
        .await
        .unwrap();
    let port_child = format!("{port_root}.2");
    ledger
        .insert_child(
            &db,
            LedgerChildRun {
                child_run_id: &port_child,
                parent_run_id: &port_root,
                question: "child",
                source_type: "analytics",
                attempt: 0,
                task_metadata: Some(spec.clone()),
            },
        )
        .await
        .unwrap();

    assert_eq!(
        written(&db, &port_root).await,
        written(&db, &direct_root).await
    );
    assert_eq!(
        written(&db, &port_child).await,
        written(&db, &direct_child).await
    );
    let direct_suspension = crud::get_suspension_with_start(&db, &direct_root)
        .await
        .unwrap()
        .expect("direct suspension");
    let port_suspension = ledger
        .suspension(&db, &port_root)
        .await
        .unwrap()
        .expect("port suspension");
    assert_eq!(
        port_suspension.resume_data.map(|d| d.stage_data),
        direct_suspension.1.map(|d| d.stage_data)
    );
    assert_eq!(
        ledger.max_child_counter(&db, &port_root).await.unwrap(),
        crud::get_max_child_counter(&db, &direct_root)
            .await
            .unwrap()
    );
    assert_eq!(ledger.max_child_counter(&db, &port_root).await.unwrap(), 2);
}
