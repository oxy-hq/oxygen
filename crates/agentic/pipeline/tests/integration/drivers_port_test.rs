//! The driver ports (`agentic_runtime::drivers`) over `PipelineDrivers`
//! (depth agentic-4, B1): a start through the port keeps the start's drop
//! guarantee, every mirrored error says what pipeline's says, and an analytics
//! event survives the trip through its row.
//!
//! Run:
//!   cargo nextest run -p agentic-pipeline --test integration -E 'test(drivers_port_test)'

use std::sync::Arc;
use std::time::Duration;

use agentic_airway::extension::pipeline_lease::CONTENDED_HOLDER;
use agentic_airway::reset::{CursorResetRefusal, NonConvergentReason, NonConvergentTable};
use agentic_analytics::AnalyticsEvent;
use agentic_core::events::Event;
use agentic_pipeline::drivers::{PipelineDeps, PipelineDrivers};
use agentic_pipeline::executor::ResetCursorsError;
use agentic_runtime::crud;
use agentic_runtime::drivers::{AgenticDrivers, StartAnalytics};
use agentic_runtime::state::RuntimeState;
use sea_orm::DatabaseConnection;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::automation_recovery_test::test_db;
use crate::starting_run_recovery_test::{HeldStart, run_in};

fn drivers(db: &DatabaseConnection) -> AgenticDrivers {
    PipelineDrivers::agentic_drivers(PipelineDeps {
        db: db.clone(),
        runtime: Arc::new(RuntimeState::telling_nobody()),
        router: Arc::new(agentic_core::task_router::NoopTaskRouter),
    })
}

/// `AnalyticsRuns::start` runs in its caller's future: a caller that stops
/// waiting after the run row is inserted (a request timeout, a disconnect)
/// drops the start, and the start's guard fails the run and frees its lease,
/// exactly as it does for `PipelineBuilder::start` called directly.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_dropped_partway_through_the_port_fails_its_run() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let ws = Uuid::new_v4();
    let (reached, gate) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let platform = Arc::new(HeldStart {
        reached: reached.clone(),
        gate,
    });
    let analytics = drivers(&db).analytics;

    let start = tokio::spawn(async move {
        let mut start = StartAnalytics::new(
            platform,
            "agents/a.agentic.yml",
            "Which oxymart stores sell the most?",
        );
        start.workspace_id = ws;
        analytics
            .start(start)
            .await
            .map(|started| started.run_id().to_string())
    });
    // Held at the connector lookup, which comes after the insert: the row
    // exists, so the drop below is a drop partway through, not before.
    tokio::time::timeout(Duration::from_secs(30), reached.notified())
        .await
        .expect("the start reached its connector lookup");
    let run_id = run_in(&db, ws).await.expect("the start inserted its run");
    let row = crud::get_run(&db, &run_id).await.unwrap().expect("run");
    assert_eq!(row.task_status.as_deref(), Some("running"));
    assert!(row.driver_id.is_some(), "the start holds the lease");

    start.abort();
    assert!(start.await.unwrap_err().is_cancelled());

    // The guard's write runs on a task of its own: wait for the row to leave
    // `running`, bounded.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let row = loop {
        let row = crud::get_run(&db, &run_id).await.unwrap().expect("run");
        if row.task_status.as_deref() != Some("running") || tokio::time::Instant::now() > deadline {
            break row;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(
        (row.task_status.as_deref(), row.error_message.as_deref()),
        (Some("failed"), Some(agentic_pipeline::START_INTERRUPTED)),
        "a start dropped through the port ends its run"
    );
    assert_eq!(
        (row.driver_id, row.driver_heartbeat_at),
        (None, None),
        "and frees its lease"
    );
}

/// Every error the port mirrors rather than moves renders exactly as
/// pipeline's own, variant by variant, so a transport that only formats it
/// writes the same body and the same terminal SSE `error`.
#[test]
fn every_mirrored_error_displays_as_pipelines() {
    type Port = agentic_runtime::airway::reset::ResetCursorsError;

    let refusals = vec![
        CursorResetRefusal::WouldDuplicate(NonConvergentTable {
            table: "orders".into(),
            reason: NonConvergentReason::AppendOnly,
        }),
        CursorResetRefusal::UnknownOwnership {
            table: "orders__items".into(),
        },
    ];
    let mut cases = vec![
        ResetCursorsError::BadRequest("unknown pipeline_ref `x`".into()),
        ResetCursorsError::Internal("cursor write failed".into()),
        ResetCursorsError::Unavailable("compile boundary unreachable".into()),
        ResetCursorsError::NotInRevision("not in revision r1".into()),
        ResetCursorsError::Refused(refusals.clone()),
    ];
    // Every lease-holder shape the pipeline's message branches on.
    for holder in [
        Uuid::new_v4().to_string(),
        format!("cursor-reset:{}", Uuid::new_v4()),
        CONTENDED_HOLDER.to_string(),
        "someone-else".to_string(),
    ] {
        cases.push(ResetCursorsError::PipelineRunning { run_id: holder });
    }
    for case in cases {
        let expected = case.to_string();
        let holder = match &case {
            ResetCursorsError::PipelineRunning { run_id } => Some(run_id.clone()),
            _ => None,
        };
        let mirrored = Port::from(case);
        assert_eq!(mirrored.to_string(), expected);
        if let Some(holder) = holder {
            assert!(
                matches!(&mirrored, Port::PipelineRunning { run_id, .. } if *run_id == holder),
                "the holder travels: {mirrored:?}"
            );
        }
    }

    // A refusal keeps its code and its table, not only its text.
    let Port::Refused(mirrored) = Port::from(ResetCursorsError::Refused(refusals.clone())) else {
        panic!("a refusal stays a refusal");
    };
    for (domain, port) in refusals.iter().zip(&mirrored) {
        assert_eq!(
            (port.kind, port.table.as_str(), port.reason.clone()),
            (domain.kind(), domain.table(), domain.to_string())
        );
    }

    // The airway start error carries the domain error's text: its `Display`
    // is the `airway: {e}` it was with the error inside.
    let domain = agentic_airway::AirwayError::Other("bad spec".into());
    let expected = format!("airway: {domain}");
    let carried = agentic_runtime::airway::AirwayRunError::Airway(domain.to_string());
    assert_eq!(carried.to_string(), expected);
    assert_eq!(
        agentic_runtime::retry::RetryError::AirwayNotServable(carried).to_string(),
        expected
    );

    // `HeadlessMode::Answer`'s string error comes back as `HeadlessError::Run`,
    // whose text is that string.
    let answer = "agent agents/a.agentic.yml failed to answer: no model";
    assert_eq!(
        agentic_runtime::errors::HeadlessError::Run(answer.into()).to_string(),
        answer
    );
}

/// An analytics event the pipeline emits reads back from its row as the same
/// event: the variants eval and slack match on, row → event → row.
#[test]
fn an_analytics_event_survives_its_row() {
    let emitted: Vec<AnalyticsEvent> = [
        serde_json::json!({ "event_type": "runtime_selected", "runtime": "react" }),
        serde_json::json!({ "event_type": "answer_result", "result_id": "r1", "sql": "select 1" }),
        serde_json::json!({
            "event_type": "query_executed", "query": "select 1", "row_count": 1,
            "duration_ms": 12, "success": true, "error": null, "columns": ["n"],
            "rows": [[1]], "source": "semantic", "is_preagg": false, "sub_spec_index": 2,
        }),
        serde_json::json!({
            "event_type": "result_chart", "result_id": "r1", "kind": "bar", "x": "store",
            "y": ["sales"], "rows": [["a", 3]],
        }),
        serde_json::json!({
            "event_type": "query_executed", "query": "select 2", "row_count": 0,
            "duration_ms": 3, "success": false, "error": "boom", "columns": [],
            "rows": [], "source": "llm", "is_preagg": true,
            "semantic_query": {
                "measures": ["orders.total"], "dimensions": ["orders.status"],
                "filters": [{ "member": "orders.status", "operator": "equals", "values": ["paid"] }],
                "time_dimensions": [{ "dimension": "orders.at", "granularity": "day", "date_range": ["2026-01-01", "2026-02-01"] }],
                "order": [{ "id": "orders.total", "desc": true }],
                "limit": 10, "assumptions": ["paid only"],
            },
        }),
        serde_json::json!({ "event_type": "query_generated", "sql": "select 3", "sub_spec_index": 1 }),
        serde_json::json!({ "event_type": "semantic_shortcut_resolved", "sql": "select 4" }),
        serde_json::json!({
            "event_type": "execution_failed", "query": "select 5", "error": "no table",
            "source": "llm", "will_retry": true,
        }),
        serde_json::json!({
            "event_type": "chart_rendered",
            "config": { "chart_type": "bar", "x": "store", "y": "sales" },
            "columns": ["store", "sales"], "rows": [["a", 3]],
        }),
    ]
    .into_iter()
    .map(|v| serde_json::from_value(v).expect("an event the pipeline emits"))
    .collect();
    for event in emitted {
        let (event_type, payload) = Event::Domain(event).serialize();
        let read = Event::<AnalyticsEvent>::from_row(&event_type, &payload).expect("reads back");
        assert!(
            matches!(read, Event::Domain(_)),
            "{event_type} is a domain event"
        );
        assert_eq!(
            read.serialize(),
            (event_type.clone(), payload),
            "{event_type}"
        );
    }
}

/// The core events eval and slack read (usage, timing, the reflection phase,
/// tool calls, fan-out) read back from their rows as the same events.
#[test]
fn a_core_event_survives_its_row() {
    use agentic_core::events::{CoreEvent, Outcome};
    let trace = || "t1".to_string();
    let emitted = vec![
        CoreEvent::StateEnter {
            state: "solving".into(),
            revision: 2,
            trace_id: trace(),
            sub_spec_index: Some(1),
        },
        CoreEvent::StateExit {
            state: "solving".into(),
            outcome: Outcome::Advanced,
            trace_id: trace(),
            sub_spec_index: None,
        },
        CoreEvent::LlmStart {
            state: "solving".into(),
            prompt_tokens: 120,
            sub_spec_index: None,
        },
        CoreEvent::LlmToken {
            token: "Re".into(),
            sub_spec_index: Some(0),
        },
        CoreEvent::LlmEnd {
            state: "solving".into(),
            output_tokens: 40,
            input_tokens: 0,
            cache_creation_input_tokens: 5,
            cache_read_input_tokens: 0,
            duration_ms: 900,
            model: "m".into(),
            sub_spec_index: None,
            advisor_calls: 0,
            advisor_input_tokens: 0,
            advisor_output_tokens: 0,
        },
        CoreEvent::LlmEnd {
            state: "reflect".into(),
            output_tokens: 1,
            input_tokens: 2,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 3,
            duration_ms: 4,
            model: "m".into(),
            sub_spec_index: Some(2),
            advisor_calls: 1,
            advisor_input_tokens: 7,
            advisor_output_tokens: 8,
        },
        CoreEvent::ThinkingStart {
            state: "solving".into(),
            sub_spec_index: None,
        },
        CoreEvent::ThinkingToken {
            token: "hm".into(),
            sub_spec_index: None,
        },
        CoreEvent::ThinkingEnd {
            state: "solving".into(),
            sub_spec_index: None,
        },
        CoreEvent::ToolCall {
            name: "query".into(),
            input: "{}".into(),
            llm_duration_ms: 0,
            sub_spec_index: None,
        },
        CoreEvent::ToolResult {
            name: "query".into(),
            output: "1".into(),
            duration_ms: 9,
            is_error: true,
            sub_spec_index: None,
        },
        CoreEvent::FanOut {
            spec_count: 3,
            trace_id: trace(),
        },
        CoreEvent::SubSpecStart {
            index: 0,
            total: 3,
            trace_id: trace(),
        },
        CoreEvent::SubSpecEnd {
            index: 0,
            trace_id: trace(),
        },
        CoreEvent::Done { trace_id: trace() },
        CoreEvent::Error {
            message: "boom".into(),
            trace_id: trace(),
        },
    ];
    for event in emitted {
        let (event_type, payload) = Event::<AnalyticsEvent>::Core(event).serialize();
        let read = Event::<AnalyticsEvent>::from_row(&event_type, &payload).expect("reads back");
        assert!(
            matches!(read, Event::Core(_)),
            "{event_type} is a core event"
        );
        assert_eq!(
            read.serialize(),
            (event_type.clone(), payload),
            "{event_type}"
        );
    }
}
