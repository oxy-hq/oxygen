//! DE-13: a comparison is queued as one request, as a backtest series is: every side in one
//! transaction under the workspace's lock, holding one slot of the in-flight cap. Sides
//! queued one by one, a slot each, let a 429 partway leave the earlier sides running unread.

use axum::http::{Method, StatusCode};
use entity::decision_runs;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use serde_json::{Value, json};
use uuid::Uuid;

use super::harness::{call, start};
use crate::decision_lifecycle::seed::{self, World};

async fn start_comparison(w: &World, sides: usize) -> (StatusCode, Value) {
    let uri = format!(
        "/projects/{}/decisions/{}/comparisons",
        w.workspace,
        seed::DECISION
    );
    let sides: Vec<Value> = (0..sides)
        .map(|i| json!({ "name": format!("side{i}"), "hold": [] }))
        .collect();
    call(Method::POST, &uri, Some(json!({ "sides": sides }))).await
}

async fn queued_runs(db: &DatabaseConnection, w: &World) -> u64 {
    decision_runs::Entity::find()
        .filter(decision_runs::Column::WorkspaceId.eq(w.workspace))
        .count(db)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_comparison_holds_one_slot_however_many_sides() {
    let (db, w) = super::harness::setup().await;
    // SAFETY: nextest runs each test in its own process, before anything reads it.
    unsafe { std::env::set_var("OXY_DECISION_MAX_IN_FLIGHT_PER_WORKSPACE", "2") };
    let one = json!({ "mode": "optimize" });
    assert_eq!(
        start(&w, seed::DECISION, one.clone()).await.0,
        StatusCode::ACCEPTED
    );
    // One slot left: the three sides take it together.
    let (status, json) = start_comparison(&w, 3).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let id: Uuid = json["comparison_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(json["runs"].as_array().unwrap().len(), 3, "{json}");
    assert_eq!(queued_runs(&db, &w).await, 4);
    // The cap is reached: the next run is refused.
    let (status, json) = start(&w, seed::DECISION, one).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{json}");
    let rows = oxy_api_decision::decision::comparison::load(&db, w.workspace, id)
        .await
        .unwrap();
    assert_eq!(rows.len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_comparison_refused_at_the_cap_queues_no_side() {
    let (db, w) = super::harness::setup().await;
    // SAFETY: nextest runs each test in its own process, before anything reads it.
    unsafe { std::env::set_var("OXY_DECISION_MAX_IN_FLIGHT_PER_WORKSPACE", "1") };
    let one = json!({ "mode": "optimize" });
    assert_eq!(start(&w, seed::DECISION, one).await.0, StatusCode::ACCEPTED);
    let (status, json) = start_comparison(&w, 3).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{json}");
    assert_eq!(queued_runs(&db, &w).await, 1, "no side was left queued");
}
