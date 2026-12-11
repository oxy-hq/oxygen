//! How a refused sample answers, the deadline, and what a cut-off sample's
//! outcome says (the submit rules themselves are Airway's,
//! `agentic_airway::preview::plan`). No database: recording against a disconnected one
//! fails, and that failure is carried in the outcome rather than failing it.

use std::time::Duration;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::TaskOutcome;
use agentic_runtime::airway::preview::SampleRefusal;
use axum::http::StatusCode;
use chrono::Utc;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::outcome::{Watched, watch};
use super::*;
use crate::runs::RunRequestError;

/// Each refusal code answers its contract status: refused and unsupported
/// samples 422, a missing sandbox 409, a bad ask 400.
#[test]
fn a_refused_sample_answers_its_codes_status() {
    for (code, status) in [
        ("sample_refused", StatusCode::UNPROCESSABLE_ENTITY),
        ("sample_unsupported", StatusCode::UNPROCESSABLE_ENTITY),
        ("sandbox_required", StatusCode::CONFLICT),
        ("resources_required", StatusCode::BAD_REQUEST),
        ("window_too_long", StatusCode::BAD_REQUEST),
    ] {
        let err = RunRequestError::Sample(SampleRefusal {
            code,
            message: "why".into(),
        });
        assert_eq!((err.code(), err.status()), (code, status));
        assert_eq!(err.to_string(), "why");
    }
}

#[test]
fn every_sample_stops_before_the_run_ceiling() {
    let d = deadline(true, 900, 60);
    assert_eq!(d.after, Duration::from_secs(900));
    assert!(d.reason.contains("OXY_PREVIEW_SAMPLE_MAX_SECS"));
    let windowed = deadline(false, 900, 60);
    assert_eq!(
        windowed.after,
        Duration::from_secs(55 * 60),
        "5 minutes under"
    );
    assert!(windowed.reason.contains("ceiling"));
    assert_eq!(
        deadline(true, 7200, 60).after,
        Duration::from_secs(55 * 60),
        "a cap above the ceiling is the ceiling"
    );
    assert_eq!(deadline(false, 900, 1).after, Duration::from_secs(60));
}

/// A task whose engine runs until it is cancelled, and then fails as the
/// Airway worker does; `finish` makes it complete on its own instead.
fn engine(finish: Option<TaskOutcome>) -> (ExecutingTask, CancellationToken) {
    let (_events_tx, events) = mpsc::channel(4);
    let (outcomes_tx, outcomes) = mpsc::channel(4);
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    tokio::spawn(async move {
        let _keep = _events_tx;
        let outcome = match finish {
            Some(outcome) => outcome,
            None => {
                token.cancelled().await;
                TaskOutcome::Failed("airway: pipeline cancelled".into())
            }
        };
        let _ = outcomes_tx.send(outcome).await;
    });
    let task = ExecutingTask {
        events,
        outcomes,
        cancel: cancel.clone(),
        answers: None,
    };
    (task, cancel)
}

fn watched(after: Duration) -> Watched {
    Watched {
        db: sea_orm::DatabaseConnection::default(),
        airway: agentic_pipeline::drivers::PipelineDrivers::detached().airway,
        workspace_id: uuid::Uuid::nil(),
        preview_key: "feat_x_abc123".into(),
        run_id: "r".into(),
        pipeline: "orders_api".into(),
        dataset: Some("raw_orders".into()),
        deadline: Deadline {
            after,
            reason: "the sample's wall-clock cap (OXY_PREVIEW_SAMPLE_MAX_SECS)",
        },
    }
}

#[tokio::test]
async fn wall_clock_cap_marks_partial() {
    let (task, cancel) = engine(None);
    let mut outer = watch(task, watched(Duration::from_millis(50)));
    let outcome = tokio::time::timeout(Duration::from_secs(10), outer.outcomes.recv())
        .await
        .expect("the cap cuts it off")
        .expect("an outcome");
    assert!(cancel.is_cancelled(), "the engine's token was cancelled");
    let TaskOutcome::Done { answer, metadata } = outcome else {
        panic!("a sample cut off at its cap is Done, partial: {outcome:?}");
    };
    let sample = &metadata.expect("metadata")["sample"];
    assert_eq!(sample["partial"], true, "{sample}");
    assert!(
        sample["partial_reason"]
            .as_str()
            .unwrap()
            .contains("OXY_PREVIEW_SAMPLE_MAX_SECS"),
        "{sample}"
    );
    assert!(answer.contains("partial"), "{answer}");

    // The controls: finishing first is not partial; a load the engine failed
    // on its own stays failed.
    let done = TaskOutcome::Done {
        answer: String::new(),
        metadata: Some(json!({ "load_id": "l" })),
    };
    let (task, _) = engine(Some(done));
    let mut outer = watch(task, watched(Duration::from_secs(30)));
    let Some(TaskOutcome::Done { metadata, .. }) = outer.outcomes.recv().await else {
        panic!("done");
    };
    let metadata = metadata.unwrap();
    assert_eq!(metadata["sample"]["partial"], false);
    assert_eq!(
        metadata["load_id"], "l",
        "the engine's own metadata is kept"
    );

    let (task, _) = engine(Some(TaskOutcome::Failed("source 500".into())));
    let mut outer = watch(task, watched(Duration::from_secs(30)));
    assert!(matches!(
        outer.outcomes.recv().await,
        Some(TaskOutcome::Failed(m)) if m == "source 500"
    ));
}

#[test]
fn the_run_detail_merges_the_ask_and_the_result() {
    let options = json!({ "pipeline_name": "p", "dataset_name": "raw_p", "window": null,
                          "resources": ["a"], "wall_clock_capped": true });
    let before = view(&options, None);
    assert_eq!(before["pipeline"], "p");
    assert_eq!(before["resources"], json!(["a"]));
    assert!(before.get("tables").is_none());
    let metadata = json!({ "sample": { "pipeline": "p", "tables": ["a"], "partial": false,
                                       "preview_pipeline": "preview:k:p" } });
    let after = view(&options, Some(&metadata));
    assert_eq!(after["tables"], json!(["a"]));
    assert_eq!(after["preview_pipeline"], "preview:k:p");
}

/// SHOULD-FIX 1: the deadline runs from the preview run's start, so a task
/// claimed again later does not get a fresh one.
#[test]
fn the_deadline_runs_from_the_runs_start() {
    let cap = deadline(true, 900, 60);
    let now = Utc::now();
    let started = |mins: i64| Some((now - chrono::Duration::minutes(mins)).fixed_offset());
    assert_eq!(
        remaining(cap, started(1), now).after,
        Duration::from_secs(840)
    );
    assert_eq!(
        remaining(cap, started(20), now).after,
        Duration::ZERO,
        "already past it"
    );
    assert_eq!(
        remaining(cap, None, now).after,
        cap.after,
        "no start recorded: the whole cap"
    );
    assert_eq!(
        remaining(
            cap,
            Some((now + chrono::Duration::minutes(1)).fixed_offset()),
            now
        )
        .after,
        cap.after,
        "a clock skewed ahead is not negative time"
    );
}
