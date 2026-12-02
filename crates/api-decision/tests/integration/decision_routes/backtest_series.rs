//! A backtest series on the start route: the span is queued as one `backtest` run per
//! window, each tagged with the series; the series holds one slot of the in-flight cap
//! however many windows it has; a window the decision cannot replay refuses the series.

use axum::http::{Method, StatusCode};
use chrono::Duration;
use oxy_api_decision::decision::store;
use serde_json::{Value, json};
use uuid::Uuid;

use super::harness::{call, start};
use crate::decision_lifecycle::backtest::with_backtest;
use crate::decision_lifecycle::seed::{self, World};

fn day(k: i64) -> String {
    (chrono::Utc::now().date_naive() - Duration::days(k)).to_string()
}

async fn start_series(w: &World, body: Value) -> (StatusCode, Value) {
    let uri = format!(
        "/projects/{}/decisions/{}/backtests",
        w.workspace,
        seed::DECISION
    );
    call(Method::POST, &uri, Some(body)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_backtest_series_queues_a_run_per_window_and_holds_one_slot() {
    let (db, w) = super::harness::setup().await;
    with_backtest(&db, &w).await;
    // SAFETY: nextest runs each test in its own process, before anything reads it.
    unsafe { std::env::set_var("OXY_DECISION_MAX_IN_FLIGHT_PER_WORKSPACE", "2") };
    // Twelve days in windows of four: the decision's horizon is four days.
    let body = json!({ "window": { "start": day(18), "end": day(6) }, "every": "4d" });
    let (status, json) = start_series(&w, body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let series = json["series_id"].as_str().unwrap().to_string();
    let runs = json["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 3, "{json}");
    for (index, r) in runs.iter().enumerate() {
        let run_id: Uuid = r["run_id"].as_str().unwrap().parse().unwrap();
        let row = store::get_run(&db, run_id).await.unwrap().expect("run row");
        assert_eq!(row.mode, "backtest");
        assert_eq!(
            row.request["series"],
            json!({ "id": series, "index": index })
        );
        assert_eq!(row.request["window"], r["window"]);
    }

    // Three windows, one slot: one more run fits under a cap of two, the next does not.
    let one = json!({ "mode": "optimize" });
    assert_eq!(
        start(&w, seed::DECISION, one.clone()).await.0,
        StatusCode::ACCEPTED
    );
    let (status, json) = start(&w, seed::DECISION, one).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{json}");

    // The series reads back window by window, nothing pooled while they are queued.
    let uri = format!("/projects/{}/decisions/backtests/{series}", w.workspace);
    let (status, json) = call(Method::GET, &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["windows"].as_array().unwrap().len(), 3);
    assert_eq!(json["pooled"]["windows_reported"], json!(0));
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_backtest_series_refuses_a_window_longer_than_the_horizon() {
    let (db, w) = super::harness::setup().await;
    with_backtest(&db, &w).await;
    let body = json!({ "window": { "start": day(20), "end": day(6) }, "every": "7d" });
    let (status, json) = start_series(&w, body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    let message = json["message"].as_str().unwrap_or_default();
    assert!(message.contains("window"), "{json}");
    let unknown = format!(
        "/projects/{}/decisions/backtests/{}",
        w.workspace,
        Uuid::new_v4()
    );
    assert_eq!(
        call(Method::GET, &unknown, None).await.0,
        StatusCode::NOT_FOUND
    );
}

/// Review F15: a window refused late in the span refuses the series with nothing queued,
/// not after the earlier windows were committed under a series id the caller never learns.
#[tokio::test(flavor = "multi_thread")]
async fn decision_backtest_series_refused_at_a_later_window_queues_nothing() {
    use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};
    let (db, w) = super::harness::setup().await;
    with_backtest(&db, &w).await;
    // Windows of four days up to tomorrow: the earlier ones are in the past, the last is not.
    let body = json!({ "window": { "start": day(10), "end": day(-1) }, "every": "4d" });
    let (status, json) = start_series(&w, body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    let queued = entity::decision_runs::Entity::find()
        .filter(entity::decision_runs::Column::WorkspaceId.eq(w.workspace))
        .count(&db)
        .await
        .unwrap();
    assert_eq!(queued, 0, "a refused series queued {queued} run(s): {json}");
}

/// Review F17: a series' windows are found by their indexed `series_id` column, written when
/// each is queued, not by a JSON path read off every run of the workspace.
#[tokio::test(flavor = "multi_thread")]
async fn decision_backtest_series_reads_its_windows_by_the_series_column() {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    let (db, w) = super::harness::setup().await;
    with_backtest(&db, &w).await;
    let body = json!({ "window": { "start": day(18), "end": day(6) }, "every": "4d" });
    let (status, json) = start_series(&w, body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let series = json["series_id"].as_str().unwrap().to_string();
    // The request no longer carries the series id; the column still does.
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "UPDATE decision_runs SET request = jsonb_set(request, '{series}', (request -> 'series') - 'id') \
         WHERE workspace_id = $1",
        [w.workspace.into()],
    ))
    .await
    .unwrap();
    let uri = format!("/projects/{}/decisions/backtests/{series}", w.workspace);
    let (status, json) = call(Method::GET, &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["windows"].as_array().unwrap().len(), 3, "{json}");
}
