//! The public decision-run routes (start, poll, cancel, detail), driven over HTTP against a
//! real database. What they pin: a run is queued at the workspace's PROMOTED revision with a
//! retry policy and empty hashes; a decision that does not exist and an app the caller
//! cannot open answer the same 404; a closed run cannot be cancelled; and a run without an
//! Airhouse says its detail is unavailable rather than looking empty.
//!
//! Run with:
//! `cargo nextest run -p oxy-app --test platform -E 'test(decision_routes)'`

mod backtest;
mod backtest_series;
mod builds;
mod comparison;
mod function;
mod harness;
mod list;
mod lost;
mod reach;
mod search;
mod semantics;

use std::sync::Arc;

use agentic_core::delegation::TaskOutcome;
use axum::http::StatusCode;
use entity::{decision_runs, org_members::OrgRole};
use oxy_api_decision::decision::store::{self, NewCandidate, Outcome};
use oxy_api_decision::decision::{DECISION_RUN_KIND, DecisionRunPayload, Mode, RunEnvironment};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    Statement,
};
use serde_json::{Value, json};
use uuid::Uuid;

use self::harness::{
    cancel, detail, guest_joins, poll, set_guest_role, set_published, setup, start, started,
};
use crate::decision_lifecycle::fake::Script;
use crate::decision_lifecycle::harness as lifecycle;
use crate::decision_lifecycle::seed::{self, World};

/// The queued task's `(spec, policy)`.
async fn queued_task(db: &DatabaseConnection, run_id: Uuid) -> (Value, Value) {
    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!(
                "SELECT spec::text AS spec, COALESCE(policy::text, 'null') AS policy \
                 FROM agentic_task_queue WHERE task_id = '{run_id}'"
            ),
        ))
        .await
        .expect("query queue")
        .expect("the task was not enqueued");
    let text = |c: &str| -> Value {
        serde_json::from_str(&row.try_get::<String>("", c).unwrap()).unwrap()
    };
    (text("spec"), text("policy"))
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_start_returns_202_and_queues() {
    let (db, w) = setup().await;
    let body = json!({
        "mode": "optimize",
        "budgets": { "max_cells": 1000, "wall_seconds": 60 },
        "detail": true,
    });
    let (status, json) = start(&w, seed::DECISION, body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    assert_eq!(json["status"], "queued");
    let run_id: Uuid = json["run_id"].as_str().unwrap().parse().unwrap();

    let row = store::get_run(&db, run_id).await.unwrap().expect("run row");
    assert_eq!(row.status, "queued");
    assert_eq!(row.workspace_id, w.workspace);
    assert_eq!(row.revision_id, w.revision, "the promoted revision");
    assert_eq!(row.app_slug, None, "a person started it, not an app");
    assert_eq!(
        row.request["apps"],
        json!([{ "app": seed::APP, "levers": seed::LEVERS }]),
        "the apps that listed the decision when it started"
    );
    assert_eq!(row.environment.as_deref(), Some("production"));
    assert_eq!(row.mode, "optimize");
    assert!(
        row.spec_hash.is_empty() && row.module_hash.is_empty(),
        "the executor pins the hashes"
    );

    let (spec, policy) = queued_task(&db, run_id).await;
    assert_eq!(spec["type"], "custom", "{spec}");
    assert_eq!(spec["kind"], DECISION_RUN_KIND);
    let payload: DecisionRunPayload = serde_json::from_value(spec["payload"].clone()).unwrap();
    assert_eq!(payload.run_id, run_id);
    assert_eq!((payload.workspace_id, payload.org_id), (w.workspace, w.org));
    assert_eq!(payload.revision_id, w.revision);
    assert_eq!(payload.decision_name, seed::DECISION);
    assert_eq!(payload.mode, Mode::Optimize);
    assert_eq!(payload.environment, RunEnvironment::Production);
    assert!(payload.keep_detail);
    assert_eq!(payload.budgets.max_cells, Some(1000));
    assert_eq!(payload.budgets.wall_seconds, Some(60));
    let retries = policy["retry"]["max_retries"].as_u64().unwrap_or(0);
    assert!(
        retries > 0,
        "a node without the executor fails the task: it must be retried ({policy})"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_unknown_decision_is_404() {
    let (_db, w) = setup().await;
    let (status, json) = start(&w, "no-such-decision", json!({ "mode": "optimize" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    let (status, _) = poll(&w, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_app_out_of_reach_is_404() {
    let (db, w) = setup().await;
    // Queued directly, and unpublished before any request: the shipped access check caches
    // its verdict per (user, app) for 60 s, so a request that saw the app open would keep it.
    let run_id = seed::queue(&db, &w, "optimize").await;
    set_published(&db, &w, false).await;
    let (status, json) = start(&w, seed::DECISION, json!({ "mode": "optimize" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "same as unknown: {json}");
    for (status, json) in [
        poll(&w, run_id).await,
        cancel(&w, run_id).await,
        detail(&w, run_id, "").await,
    ] {
        assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    }
    let row = store::get_run(&db, run_id).await.unwrap().unwrap();
    assert_eq!(row.status, "queued", "an out-of-reach cancel did nothing");
}

/// A decision belongs to no app: who may publish decisions in the org (an Owner) starts
/// and reads its runs whatever the apps' reach.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_publisher_reaches_runs_without_the_app() {
    let (db, w) = setup().await;
    set_guest_role(&db, &w, OrgRole::Owner).await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    set_published(&db, &w, false).await;
    let (status, json) = start(&w, seed::DECISION, json!({ "mode": "optimize" })).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let (status, json) = poll(&w, run_id).await;
    assert_eq!(status, StatusCode::OK, "{json}");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_staging_needs_non_production_reach() {
    let (_db, w) = setup().await;
    let body = json!({ "mode": "optimize", "environment": "staging" });
    let (status, json) = start(&w, seed::DECISION, body).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_evaluate_without_candidates_is_400() {
    let (_db, w) = setup().await;
    for body in [
        json!({ "mode": "evaluate" }),
        json!({ "mode": "evaluate", "candidates": [] }),
    ] {
        let (status, json) = start(&w, seed::DECISION, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_in_flight_cap_is_429() {
    let (_db, w) = setup().await;
    // SAFETY: nextest runs each test in its own process, before anything reads it.
    unsafe { std::env::set_var("OXY_DECISION_MAX_IN_FLIGHT_PER_WORKSPACE", "2") };
    started(&w, json!({ "mode": "optimize" })).await;
    started(&w, json!({ "mode": "optimize" })).await;
    let (status, json) = start(&w, seed::DECISION, json!({ "mode": "optimize" })).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{json}");
    assert!(
        json["message"].as_str().unwrap_or("").contains('2'),
        "{json}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_poll_shows_progress_and_candidates() {
    let (db, w) = setup().await;
    let candidates = json!([{ "ship_qty": 4 }]);
    let run_id = started(&w, json!({ "mode": "evaluate", "candidates": candidates })).await;
    let (status, json) = poll(&w, run_id).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["run"]["status"], "queued");

    store::mark_running(&db, store::Claimant::no_claim(run_id))
        .await
        .unwrap();
    store::record_progress(&db, store::Claimant::no_claim(run_id), 1, Some(2))
        .await
        .unwrap();
    let (_, json) = poll(&w, run_id).await;
    assert_eq!(json["run"]["status"], "running");
    assert!(
        json["run"]["input_notes"].is_null(),
        "no notes until the run closes"
    );
    assert_eq!(
        json["run"]["progress"],
        json!({ "batches_done": 1, "batches_planned": 2 })
    );

    let candidate = |ordinal, role: &str, qty| NewCandidate {
        ordinal,
        role: role.into(),
        parameters: json!({ "ship_qty": qty }),
        scenarios_scored: 4,
        score: json!({ "p50": 1.5 }),
        metrics: json!({ "lost": { "p50": 1.5 } }),
        vs_baseline: None,
    };
    let outcome = Outcome {
        candidates: vec![candidate(0, "baseline", 0), candidate(1, "evaluated", 4)],
        sensitivity: Some(json!({ "ship_qty": 0.5 })),
        batches_done: 2,
        detail_status: None,
        input_notes: Some(json!({ "demand": { "source": "projection", "negative_draws": 3 } })),
        backtest: None,
        recording: None,
    };
    assert!(
        store::finish_run(&db, store::Claimant::no_claim(run_id), outcome)
            .await
            .unwrap()
    );
    let (_, json) = poll(&w, run_id).await;
    let run = &json["run"];
    assert_eq!(run["status"], "done");
    assert_eq!(run["progress"]["batches_done"], 2);
    assert!(
        run["hashes"].is_object() && run.get("seed").is_some(),
        "{run}"
    );
    assert!(run["error"].is_null() && run["partial_reason"].is_null());
    assert_eq!(run["input_notes"]["demand"]["negative_draws"], 3, "{run}");
    let roles: Vec<&str> = (json["candidates"].as_array().unwrap().iter())
        .map(|c| c["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["baseline", "evaluated"]);
    assert_eq!(
        json["candidates"][1]["parameters"],
        json!({ "ship_qty": 4 })
    );
    assert_eq!(json["sensitivity"], json!({ "ship_qty": 0.5 }));
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_cancel_running_run() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    store::mark_running(&db, store::Claimant::no_claim(run_id))
        .await
        .unwrap();
    let (status, json) = cancel(&w, run_id).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["status"], "cancelled");
    let row = store::get_run(&db, run_id).await.unwrap().unwrap();
    assert_eq!(row.status, "cancelled");
    let flagged = agentic_runtime::crud::is_cancel_requested(&db, &run_id.to_string())
        .await
        .unwrap();
    assert!(flagged, "the worker driving the run is told to stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_cancel_finished_run_is_409() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    store::mark_running(&db, store::Claimant::no_claim(run_id))
        .await
        .unwrap();
    assert!(
        store::finish_run(&db, store::Claimant::no_claim(run_id), Outcome::default())
            .await
            .unwrap()
    );
    let (status, json) = cancel(&w, run_id).await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    let row = store::get_run(&db, run_id).await.unwrap().unwrap();
    assert_eq!(row.status, "done", "a finished run stays finished");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_detail_reports_unavailable_without_airhouse() {
    let (_db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize", "detail": true })).await;
    let (status, json) = detail(&w, run_id, "candidate=0&entity=A&limit=50000").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["rows"], json!([]));
    assert_eq!(json["truncated"], false);
    let why = json["detail_status"].as_str().unwrap_or_default();
    assert!(
        why.starts_with("unavailable") && why.contains("no Airhouse"),
        "{json}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_bad_candidate_is_400_and_queues_nothing() {
    let (db, w) = setup().await;
    for (candidate, names) in [
        (json!({ "nope": 1 }), "nope"),
        (json!({ "ship_qty": "lots" }), "ship_qty"),
    ] {
        let body = json!({ "mode": "evaluate", "candidates": [candidate] });
        let (status, json) = start(&w, seed::DECISION, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
        let message = json["message"].as_str().unwrap_or_default();
        assert!(
            message.contains("candidate 1") && message.contains(names),
            "{json}"
        );
    }
    let queued = decision_runs::Entity::find()
        .filter(decision_runs::Column::WorkspaceId.eq(w.workspace))
        .count(&db)
        .await
        .unwrap();
    assert_eq!(queued, 0, "a refused start writes no run");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_run_of_another_workspace_is_404() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    // Another workspace whose gate the caller passes: the run is not its. An org holds one
    // workspace, so it is another org's, which the caller is a member of too.
    let other = seed::other_workspace(&db).await;
    guest_joins(&db, &w, other).await;
    let elsewhere = World {
        workspace: other,
        ..w.clone()
    };
    for (status, json) in [
        poll(&elsewhere, run_id).await,
        cancel(&elsewhere, run_id).await,
        detail(&elsewhere, run_id, "").await,
    ] {
        assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    }
    let row = store::get_run(&db, run_id).await.unwrap().unwrap();
    assert_eq!(
        row.status, "queued",
        "the cancel under the other workspace did nothing"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_cancelled_queued_run_never_executes() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    let (status, json) = cancel(&w, run_id).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    // The task the route queued, claimed late: the executor finds the run closed.
    let script = Arc::new(Script::default());
    let outcome = lifecycle::run(
        &lifecycle::executor(&db, &script),
        &lifecycle::payload(&w, run_id, Mode::Optimize),
    )
    .await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert_eq!(script.calls(), 0, "no module call for a cancelled run");
    let row = store::get_run(&db, run_id).await.unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.started_at), ("cancelled", None));
}
