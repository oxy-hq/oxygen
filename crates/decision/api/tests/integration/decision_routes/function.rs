//! The start and read `ctx.math` reaches through the app-core seam
//! (`oxy_api_decision::decision::from_function`), against the same database the routes use: one
//! candidate cap for both, and a function's read scoped to its workspace and its app.

use axum::http::StatusCode;
use entity::decision_runs;
use std::collections::BTreeMap;

use async_trait::async_trait;
use oxy_api_decision::decision::detail::{DetailFilter, DetailSink, DetailStatus};
use oxy_api_decision::decision::from_function::{
    detail_for_app, latest_for_app, read_for_app, start_for_app,
};
use oxy_api_decision::decision::start::MAX_CANDIDATES;
use oxy_decision::DetailRow;
use oxy_surface_core::function_seam::{
    DecisionDetailQuery, DecisionLatestRun, DecisionRunBudgets, DecisionRunEnvironment,
    DecisionRunError, DecisionRunMode, DecisionRunStart,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, Set};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::harness::{setup, start, started};
use crate::decision_lifecycle::seed::{self, World};

fn candidates(n: usize) -> Vec<Map<String, Value>> {
    let one = json!({ "ship_qty": 1 }).as_object().unwrap().clone();
    vec![one; n]
}

fn function_start(w: &World, candidates: Vec<Map<String, Value>>) -> DecisionRunStart {
    DecisionRunStart {
        workspace_id: w.workspace,
        org_id: w.org,
        app_slug: seed::APP.into(),
        decision_name: seed::DECISION.into(),
        mode: DecisionRunMode::Evaluate,
        candidates,
        budgets: DecisionRunBudgets::default(),
        environment: DecisionRunEnvironment::Production,
        keep_detail: false,
        window: None,
        parameters: None,
        hold: Vec::new(),
    }
}

/// One cap on the candidates a run is queued with, refused with the count and the cap,
/// on the public route and for a function alike, before anything is written.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_too_many_candidates_is_400_for_the_route_and_a_function() {
    let (db, w) = setup().await;
    let over = MAX_CANDIDATES + 1;
    let body = json!({ "mode": "evaluate", "candidates": candidates(over) });
    let (status, json) = start(&w, seed::DECISION, body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    let message = json["message"].as_str().unwrap_or_default();
    assert!(
        message.contains(&over.to_string()) && message.contains(&MAX_CANDIDATES.to_string()),
        "{json}"
    );

    let refused = start_for_app(
        crate::no_runtime::shared(),
        &db,
        function_start(&w, candidates(over)),
    )
    .await;
    let Err(DecisionRunError::BadRequest(message)) = refused else {
        panic!("a function's start over the cap is a bad request: {refused:?}");
    };
    assert!(message.contains(&over.to_string()), "{message}");

    let queued = decision_runs::Entity::find()
        .filter(decision_runs::Column::WorkspaceId.eq(w.workspace))
        .count(&db)
        .await
        .unwrap();
    assert_eq!(queued, 0, "a refused start writes no run");
    start_for_app(
        crate::no_runtime::shared(),
        &db,
        function_start(&w, candidates(MAX_CANDIDATES)),
    )
    .await
    .expect("exactly the cap is queued");
}

/// A function reads a run only in its own workspace and only of its own app: the real
/// workspace-filtered read, not just the app predicate.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_function_reads_only_its_workspace_and_app_runs() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    let other = seed::other_workspace(&db).await;

    let own = read_for_app(&db, w.workspace, seed::APP, run_id)
        .await
        .unwrap();
    assert_eq!(
        own.expect("its own run")["run"]["run_id"],
        run_id.to_string()
    );
    let elsewhere = read_for_app(&db, other, seed::APP, run_id).await.unwrap();
    assert!(elsewhere.is_none(), "another workspace's run is not found");
    let other_app = read_for_app(&db, w.workspace, "other-app", run_id)
        .await
        .unwrap();
    assert!(other_app.is_none(), "another app's run is not found");
}

/// Close `run_id` as `status`, `minutes` after a fixed time, as the worker would.
async fn close_as(db: &sea_orm::DatabaseConnection, run_id: Uuid, status: &str, minutes: i64) {
    let at = chrono::DateTime::parse_from_rfc3339("2026-11-22T00:00:00Z").unwrap()
        + chrono::Duration::minutes(minutes);
    let mut row: decision_runs::ActiveModel = decision_runs::Entity::find_by_id(run_id)
        .one(db)
        .await
        .unwrap()
        .expect("the run")
        .into();
    row.status = Set(status.into());
    row.finished_at = Set(Some(at));
    row.update(db).await.expect("close the run");
}

/// `latestRun` is the newest `done` run of the decision in the mode asked, of the
/// function's environment, that the app may read: a newer run still going, one that
/// failed, one of another mode, and anything another app cannot read are passed over.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_function_reads_the_newest_done_run_of_a_mode() {
    let (db, w) = setup().await;
    // Each closed as soon as it is queued: the workspace's in-flight cap is small.
    let optimize = json!({ "mode": "optimize" });
    let older = started(&w, optimize.clone()).await;
    close_as(&db, older, "done", 1).await;
    let newest = started(&w, optimize.clone()).await;
    close_as(&db, newest, "done", 2).await;
    let failed = started(&w, optimize.clone()).await;
    close_as(&db, failed, "failed", 3).await;
    let evaluate = json!({ "mode": "evaluate", "candidates": [{ "ship_qty": 1 }] });
    let evaluated = started(&w, evaluate).await;
    close_as(&db, evaluated, "done", 4).await;
    // Still queued, and the newest: passed over.
    started(&w, optimize).await;

    let query = |app: &str, mode, environment| DecisionLatestRun {
        workspace_id: w.workspace,
        app_slug: app.to_string(),
        decision_name: seed::DECISION.to_string(),
        mode,
        environment,
    };
    let prod = DecisionRunEnvironment::Production;
    let found = latest_for_app(&db, query(seed::APP, DecisionRunMode::Optimize, prod))
        .await
        .unwrap()
        .expect("a done optimize run");
    assert_eq!(found["run"]["run_id"], newest.to_string());
    let found = latest_for_app(&db, query(seed::APP, DecisionRunMode::Evaluate, prod))
        .await
        .unwrap()
        .expect("a done evaluate run");
    assert_eq!(found["run"]["run_id"], evaluated.to_string());

    let none = |q| async { latest_for_app(&db, q).await.unwrap() };
    assert!(
        none(query(seed::APP, DecisionRunMode::Backtest, prod))
            .await
            .is_none()
    );
    assert!(
        none(query("other-app", DecisionRunMode::Optimize, prod))
            .await
            .is_none()
    );
    let staging = DecisionRunEnvironment::Staging;
    assert!(
        none(query(seed::APP, DecisionRunMode::Optimize, staging))
            .await
            .is_none(),
        "a staging function reads staging's runs, and there are none"
    );
}

/// Two entities' `actions.list_qty` for candidates 0 and 1, honouring the filter as the
/// Airhouse SQL does, and recording what it was asked.
#[derive(Default)]
struct Actions(std::sync::Mutex<Vec<DetailFilter>>);

#[async_trait]
impl DetailSink for Actions {
    async fn write(&self, _: Uuid, _: Uuid, _: &[DetailRow]) -> Result<DetailStatus, String> {
        unreachable!("read only")
    }

    async fn read(&self, _: Uuid, _: Uuid, f: DetailFilter) -> Result<Vec<DetailRow>, String> {
        self.0.lock().unwrap().push(f.clone());
        let mut rows = vec![];
        for candidate in [0usize, 1] {
            for (entity, qty) in [("SKU-1", 12.0), ("SKU-2", 0.0)] {
                let row = DetailRow {
                    candidate,
                    entity: entity.into(),
                    t: 0,
                    field: "actions.list_qty".into(),
                    quantiles: BTreeMap::from([("p50".to_string(), Some(qty))]),
                };
                let keep = f.candidate.is_none_or(|c| c as usize == candidate)
                    && f.entity.as_ref().is_none_or(|e| *e == row.entity)
                    && f.field.as_ref().is_none_or(|x| *x == row.field);
                if keep {
                    rows.push(row);
                }
            }
        }
        rows.truncate(f.limit as usize);
        Ok(rows)
    }
}

fn detail_query(w: &World, app: &str, run_id: Uuid) -> DecisionDetailQuery {
    DecisionDetailQuery {
        workspace_id: w.workspace,
        app_slug: app.into(),
        run_id,
        candidate: Some(1),
        entity: None,
        field: Some("actions.list_qty".into()),
        limit: None,
    }
}

/// `detail` reads a run's per-entity rows for the app that may read the run, unscoped as
/// `ctx.math.run` is (every entity, any candidate), through the route's own read; another
/// app's run, or another workspace's, is not found and the sink is never asked.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_function_reads_its_runs_detail() {
    let (db, w) = setup().await;
    let run_id = started(
        &w,
        json!({ "mode": "evaluate", "candidates": [{ "ship_qty": 1 }], "detail": true }),
    )
    .await;
    let sink = Actions::default();

    let view = detail_for_app(&db, &sink, detail_query(&w, seed::APP, run_id))
        .await
        .unwrap()
        .expect("its own run");
    let rows = view["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 2, "{view}");
    assert!(rows.iter().all(|r| r["candidate"] == 1), "{view}");
    assert_eq!(rows[0]["entity"], "SKU-1");
    assert_eq!(view["truncated"], false);
    assert_eq!(view["reach"], Value::Null, "a function is unscoped");
    let asked = sink.0.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].within, None, "no reach narrowing");

    let other_app = detail_for_app(&db, &sink, detail_query(&w, "other-app", run_id))
        .await
        .unwrap();
    assert!(other_app.is_none(), "another app's run is not found");
    let mut elsewhere = detail_query(&w, seed::APP, run_id);
    elsewhere.workspace_id = Uuid::new_v4();
    assert!(
        detail_for_app(&db, &sink, elsewhere)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        sink.0.lock().unwrap().len(),
        1,
        "the sink is asked only for the app's own run"
    );
}
