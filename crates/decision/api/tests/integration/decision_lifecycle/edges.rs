//! Progress and refusals at the edges: a run that keeps detail, a filter that matches nothing.

use std::sync::Arc;

use agentic_core::delegation::TaskOutcome;
use oxy_api_decision::decision::detail::NoDetailSink;
use oxy_api_decision::decision::{DecisionRunExecutor, Mode};
use oxy_decision::DecisionError;
use serde_json::{Map, json};

use super::fake::{FakeHost, Script};
use super::harness::{NoEntities, candidates, executor, payload, row, run, setup};
use super::seed;

/// Review Important 1: a done evaluate run that keeps detail reports all its batches. Detail
/// batches never reach the hooks (ruling R9), so the hooks' count alone would say 0 of 2.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_done_detail_run_reports_every_batch() {
    let (db, w) = setup().await;
    let script = Arc::new(Script::default());
    let run_id = seed::queue(&db, &w, "evaluate").await;
    let mut p = payload(&w, run_id, Mode::Evaluate);
    let mut ship = Map::new();
    ship.insert("ship_qty".into(), json!(8));
    p.candidates = vec![ship];
    p.keep_detail = true;
    let outcome = run(&executor(&db, &script), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "done");
    assert_eq!(r.batches_planned, Some(2));
    assert_eq!(r.batches_done, 2, "done means every planned batch ran");
    assert_eq!(
        r.detail_status.as_deref(),
        Some("unavailable: detail sink not configured")
    );
    assert_eq!(candidates(&db, run_id).await.len(), 2);
}

/// Review Minor 7: an entity filter that matches nothing is refused before the module opens.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_no_entities_is_refused_before_the_module_opens() {
    let (db, w) = setup().await;
    let script = Arc::new(Script::default());
    let x = DecisionRunExecutor::new(
        db.clone(),
        Arc::new(FakeHost(script.clone())),
        Arc::new(NoDetailSink),
        Arc::new(NoEntities),
        crate::no_runtime::ports(),
    )
    .with_run_queue(crate::durable_run_queue::run_queue_arc());
    let run_id = seed::queue(&db, &w, "optimize").await;
    let outcome = run(&x, &payload(&w, run_id, Mode::Optimize)).await;
    assert!(matches!(outcome, TaskOutcome::Failed(_)), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "failed");
    assert_eq!(r.error, Some(DecisionError::NoEntities.to_string()));
    assert!(
        script.opens.lock().unwrap().is_empty(),
        "the module never opened"
    );
}
