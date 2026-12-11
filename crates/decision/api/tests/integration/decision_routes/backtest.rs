//! `mode: "backtest"` on the start route: a past window (and optional then-live
//! `parameters` and counterfactual candidates) is queued as given; a window missing,
//! unreadable, backwards or unfinished, or a decision with nothing to compare, is refused at
//! start and queues nothing.

use axum::http::StatusCode;
use chrono::{Duration, Utc};
use oxy_api_decision::decision::from_function::start_for_app;
use oxy_api_decision::decision::store;
use oxy_api_decision::decision::{DecisionRunPayload, Mode};
use oxy_decision_wire::window::DecisionWindow;
use oxy_surface_core::function_seam::{
    DecisionRunBudgets, DecisionRunEnvironment, DecisionRunError, DecisionRunMode, DecisionRunStart,
};
use serde_json::json;
use uuid::Uuid;

use super::harness::{setup, start};
use super::queued_task;
use crate::decision_lifecycle::backtest::{window, with_backtest};
use crate::decision_lifecycle::seed::{self, World};

#[tokio::test(flavor = "multi_thread")]
async fn backtest_mode_accepted() {
    let (db, w) = setup().await;
    let win = window();
    let body = json!({
        "mode": "backtest",
        "window": { "start": win.start, "end": win.end },
    });
    let (status, json) = start(&w, seed::DECISION, body.clone()).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "no `backtest:` block: {json}"
    );
    assert!(
        json["message"].as_str().unwrap().contains("backtest"),
        "{json}"
    );

    with_backtest(&db, &w).await;
    let mut full = body.clone();
    full["parameters"] = json!({ "ship_qty": 2 });
    full["candidates"] = json!([{ "ship_qty": 8 }]);
    let (status, json) = start(&w, seed::DECISION, full).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let run_id: Uuid = json["run_id"].as_str().unwrap().parse().unwrap();
    let row = store::get_run(&db, run_id).await.unwrap().expect("run row");
    assert_eq!(row.mode, "backtest");
    assert_eq!(
        row.request["window"],
        json!({ "start": win.start, "end": win.end })
    );
    let (spec, _) = queued_task(&db, run_id).await;
    let payload: DecisionRunPayload = serde_json::from_value(spec["payload"].clone()).unwrap();
    assert_eq!(payload.mode, Mode::Backtest);
    assert_eq!(payload.window, Some(win.clone()));
    assert_eq!(payload.parameters.unwrap()["ship_qty"], json!(2));
    assert_eq!(payload.candidates.len(), 1);

    let (status, json) = start(&w, seed::DECISION, body).await;
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "candidates are optional: {json}"
    );

    for (bad, says) in [
        (json!({ "mode": "backtest" }), "window"),
        (
            json!({ "mode": "backtest", "window": { "start": win.end, "end": win.start } }),
            "before",
        ),
        (
            json!({ "mode": "backtest", "window": { "start": "soon", "end": win.end } }),
            "window.start",
        ),
        (
            // Within the horizon (review minor 7 checks the length first), in the future.
            json!({ "mode": "backtest", "window": { "start": "2998-12-30", "end": "2999-01-01" } }),
            "after now",
        ),
        (
            json!({ "mode": "backtest", "window": { "start": win.start, "end": win.end },
                 "parameters": { "ship_qty": "lots" } }),
            "parameters",
        ),
        (
            json!({ "mode": "optimize", "window": { "start": win.start, "end": win.end } }),
            "backtest",
        ),
    ] {
        let (status, json) = start(&w, seed::DECISION, bad.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {json}");
        let message = json["message"].as_str().unwrap_or_default();
        assert!(message.contains(says), "{bad}: {json}");
    }
}

/// Ruling B11: a window of more buckets than `horizon.length` (the seed's is 4 days) is
/// refused at start, naming both, on the route and for a function (`ctx.math`) alike.
#[tokio::test(flavor = "multi_thread")]
async fn backtest_window_longer_than_the_horizon_is_refused() {
    let (db, w) = setup().await;
    with_backtest(&db, &w).await;
    let day = |k: i64| (Utc::now().date_naive() - Duration::days(k)).to_string();
    let long = DecisionWindow {
        start: day(10),
        end: day(5),
    };
    let body = json!({ "mode": "backtest", "window": { "start": long.start, "end": long.end } });
    let (status, json) = start(&w, seed::DECISION, body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("is 5 ") && message.contains("of 4 "),
        "{json}"
    );

    let refused = start_for_app(
        crate::no_runtime::shared(),
        &db,
        function_backtest(&w, long),
    )
    .await;
    let Err(DecisionRunError::BadRequest(message)) = refused else {
        panic!("a function's over-long window is a bad request: {refused:?}");
    };
    assert!(
        message.contains("is 5 ") && message.contains("of 4 "),
        "{message}"
    );
    start_for_app(
        crate::no_runtime::shared(),
        &db,
        function_backtest(&w, window()),
    )
    .await
    .expect("a window of exactly the horizon is queued");
}

fn function_backtest(w: &World, window: DecisionWindow) -> DecisionRunStart {
    DecisionRunStart {
        workspace_id: w.workspace,
        org_id: w.org,
        app_slug: seed::APP.into(),
        decision_name: seed::DECISION.into(),
        mode: DecisionRunMode::Backtest,
        candidates: Vec::new(),
        budgets: DecisionRunBudgets::default(),
        environment: DecisionRunEnvironment::Production,
        keep_detail: false,
        window: Some(window),
        parameters: None,
        hold: Vec::new(),
    }
}
