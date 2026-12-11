//! The `EventRegistry` against a real PostgreSQL database: events persisted,
//! then replayed through the registry as the frontend reads them.
//!
//! These were `integration_tests`'s, which moved to `oxy-airconductor-worker`
//! with the worker (AC1 PR 2); they test this crate's registry, so they came
//! back (AC1 PR 3).

use agentic_runtime::crud;
use agentic_runtime::event_registry::EventRegistry;
use serde_json::json;

use crate::db_support::test_db;

/// Generate a unique run ID for test isolation.
fn test_run_id() -> String {
    format!("test-{}", uuid::Uuid::new_v4())
}

// ── EventRegistry integration tests ─────────────────────────────────────────

#[tokio::test]
async fn test_registry_processes_analytics_core_events() {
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
            json!({"token": "hello", "sub_spec_index": null}).to_string(),
            0,
        ),
        (
            2,
            "state_exit".to_string(),
            json!({"state": "clarifying", "outcome": "advanced", "trace_id": "t"}).to_string(),
            0,
        ),
        (
            3,
            "done".to_string(),
            json!({"answer": "42", "trace_id": "t"}).to_string(),
            0,
        ),
    ];
    crud::batch_insert_events(&db, &run_id, &events)
        .await
        .unwrap();

    let mut registry = EventRegistry::new();
    registry.register("analytics", agentic_analytics::event_handler());
    let mut processor = registry.stream_processor("analytics");

    let rows = crud::get_events_after(&db, &run_id, -1).await.unwrap();
    let mut ui_events = Vec::new();
    for row in rows {
        ui_events.extend(processor.process(&row.event_type, &row.payload));
    }

    // Verify core events are transformed correctly.
    let event_types: Vec<&str> = ui_events.iter().map(|(et, _)| et.as_str()).collect();
    assert!(event_types.contains(&"step_start"));
    assert!(event_types.contains(&"text_delta"));
    assert!(event_types.contains(&"step_end"));
    assert!(event_types.contains(&"done"));
}

#[tokio::test]
async fn test_registry_processes_builder_domain_events() {
    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();

    crud::insert_run(&db, &run_id, "Q", None, "builder", None, uuid::Uuid::nil())
        .await
        .unwrap();

    let events = vec![
        (
            0,
            "state_enter".to_string(),
            json!({"state": "solving", "revision": 0, "trace_id": "t"}).to_string(),
            0,
        ),
        (
            1,
            "tool_used".to_string(),
            json!({"tool_name": "read_file", "summary": "Read config.yml"}).to_string(),
            0,
        ),
        (
            2,
            "file_change_pending".to_string(),
            json!({"file_path": "config.yml", "description": "Update DB", "new_content": "..."})
                .to_string(),
            0,
        ),
        (
            3,
            "done".to_string(),
            json!({"answer": "done", "trace_id": "t"}).to_string(),
            0,
        ),
    ];
    crud::batch_insert_events(&db, &run_id, &events)
        .await
        .unwrap();

    // The runtime routes by source type and never knows a domain's events:
    // an inline handler that passes its rows through stands in for one.
    let mut registry = EventRegistry::new();
    registry.register("builder", pass_through_handler());
    let mut processor = registry.stream_processor("builder");

    let rows = crud::get_events_after(&db, &run_id, -1).await.unwrap();
    let mut ui_events = Vec::new();
    for row in rows {
        ui_events.extend(processor.process(&row.event_type, &row.payload));
    }

    let event_types: Vec<&str> = ui_events.iter().map(|(et, _)| et.as_str()).collect();
    assert!(
        event_types.contains(&"step_start"),
        "missing step_start: {:?}",
        event_types
    );
    assert!(
        event_types.contains(&"tool_used"),
        "missing tool_used: {:?}",
        event_types
    );
    assert!(
        event_types.contains(&"file_change_pending"),
        "missing file_change_pending: {:?}",
        event_types
    );
    assert!(
        event_types.contains(&"done"),
        "missing done: {:?}",
        event_types
    );
}

/// A domain handler that hands every domain row on unchanged.
fn pass_through_handler() -> agentic_runtime::event_registry::DomainHandler {
    use std::sync::Arc;
    agentic_runtime::event_registry::DomainHandler {
        processor: Arc::new(|ty, payload| Some(vec![(ty.to_string(), payload.clone())])),
        summary_fn: Arc::new(|_| None),
        tool_summary_fn: Arc::new(|_, _| None),
        should_accumulate: Some(Arc::new(|_| false)),
    }
}

/// `delegation_started` and `delegation_completed` are coordinator-emitted events.
/// They must survive the StreamProcessor and appear as UiBlocks on the frontend.
/// This test persists them to the DB then replays through the registry, asserting
/// that both event types are present in the output — not silently dropped.
#[tokio::test]
async fn test_registry_passes_through_delegation_ui_blocks() {
    let Some(db) = test_db().await else {
        return;
    };
    let run_id = test_run_id();
    let child_run_id = test_run_id();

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

    // Simulate the exact sequence the coordinator persists for a builder delegation.
    let events = vec![
        (
            0,
            "state_enter".to_string(),
            json!({"state": "clarifying", "revision": 0, "trace_id": "t"}).to_string(),
            0,
        ),
        (
            1,
            "delegation_started".to_string(),
            json!({
                "event_type": "delegation_started",
                "child_task_id": child_run_id,
                "target": "agent:__builder__",
                "request": "create missing metric",
            })
            .to_string(),
            0,
        ),
        (
            2,
            "delegation_completed".to_string(),
            json!({
                "event_type": "delegation_completed",
                "child_task_id": child_run_id,
                "success": true,
                "answer": "built the metric",
            })
            .to_string(),
            0,
        ),
        (
            3,
            "done".to_string(),
            json!({"answer": "analytics answer", "trace_id": "t"}).to_string(),
            0,
        ),
    ];
    crud::batch_insert_events(&db, &run_id, &events)
        .await
        .unwrap();

    let mut registry = EventRegistry::new();
    registry.register("analytics", agentic_analytics::event_handler());
    let mut processor = registry.stream_processor("analytics");

    let rows = crud::get_events_after(&db, &run_id, -1).await.unwrap();
    let mut ui_events: Vec<(String, serde_json::Value)> = Vec::new();
    for row in rows {
        ui_events.extend(processor.process(&row.event_type, &row.payload));
    }

    let event_types: Vec<&str> = ui_events.iter().map(|(et, _)| et.as_str()).collect();

    assert!(
        event_types.contains(&"delegation_started"),
        "delegation_started must reach the frontend as a UiBlock: {event_types:?}"
    );
    assert!(
        event_types.contains(&"delegation_completed"),
        "delegation_completed must reach the frontend as a UiBlock: {event_types:?}"
    );

    // Verify payload fields the frontend relies on.
    let started = ui_events
        .iter()
        .find(|(et, _)| et == "delegation_started")
        .map(|(_, p)| p)
        .unwrap();
    assert_eq!(
        started["child_task_id"].as_str(),
        Some(child_run_id.as_str()),
        "delegation_started payload must carry child_task_id"
    );
    assert_eq!(
        started["target"].as_str(),
        Some("agent:__builder__"),
        "delegation_started payload must carry target"
    );

    let completed = ui_events
        .iter()
        .find(|(et, _)| et == "delegation_completed")
        .map(|(_, p)| p)
        .unwrap();
    assert_eq!(
        completed["success"].as_bool(),
        Some(true),
        "delegation_completed payload must carry success flag"
    );
    assert_eq!(
        completed["child_task_id"].as_str(),
        Some(child_run_id.as_str()),
        "delegation_completed payload must carry child_task_id"
    );
}
