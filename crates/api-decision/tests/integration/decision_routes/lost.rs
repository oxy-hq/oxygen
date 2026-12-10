//! Review I4: a run whose queue task ended without the executor's terminal write (a failed
//! terminal write, retries spent on nodes without the decision host, a task dead-lettered
//! after its workers died) is closed `failed` when it is read or counted, never left
//! `running` or `queued` for good.

use axum::http::{Method, StatusCode};
use oxy_api_decision::decision::store;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use serde_json::json;
use uuid::Uuid;

use super::harness::{call, poll, setup, start, started};
use crate::decision_lifecycle::seed;

const LOST: &str = "the worker lost this run";

/// End the run's queue task (`task_id` is the run id) with `status`.
async fn end_task(db: &DatabaseConnection, run_id: Uuid, status: &str) {
    let ended = db
        .execute_raw(Statement::from_string(
            db.get_database_backend(),
            format!(
                "UPDATE agentic_task_queue SET queue_status = '{status}' \
                 WHERE task_id = '{run_id}'"
            ),
        ))
        .await
        .expect("end the task");
    assert_eq!(ended.rows_affected(), 1, "the start route queued the task");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_dead_lettered_run_reads_failed() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    store::mark_running(&db, store::Claimant::no_claim(run_id))
        .await
        .unwrap();
    let (_, json) = poll(&w, run_id).await;
    assert_eq!(
        json["run"]["status"], "running",
        "a live task's run is left alone"
    );

    end_task(&db, run_id, "dead").await;
    let (status, json) = poll(&w, run_id).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["run"]["status"], "failed", "{json}");
    assert_eq!(json["run"]["error"], LOST);
    let r = store::get_run(&db, run_id).await.unwrap().unwrap();
    assert_eq!(
        r.status, "failed",
        "closed in the row, not only in the view"
    );
    assert!(r.finished_at.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_lost_run_stops_counting_in_flight() {
    let (db, w) = setup().await;
    // SAFETY: nextest runs each test in its own process, before anything reads it.
    unsafe { std::env::set_var("OXY_DECISION_MAX_IN_FLIGHT_PER_WORKSPACE", "1") };
    let lost = started(&w, json!({ "mode": "optimize" })).await;
    let (status, json) = start(&w, seed::DECISION, json!({ "mode": "optimize" })).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{json}");

    // Its retries spent on nodes without the decision host: the row is still `queued`.
    end_task(&db, lost, "failed").await;
    let (status, json) = start(&w, seed::DECISION, json!({ "mode": "optimize" })).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let r = store::get_run(&db, lost).await.unwrap().unwrap();
    assert_eq!(
        (r.status.as_str(), r.error.as_deref()),
        ("failed", Some(LOST))
    );
}

/// Review Minor 4: the reason the queue recorded for the task (on its `agentic_runs` twin)
/// rides the close, after the fixed text; with none, the fixed text alone (above).
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_lost_run_carries_the_queues_reason() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    store::mark_running(&db, store::Claimant::no_claim(run_id))
        .await
        .unwrap();
    db.execute_raw(Statement::from_string(
        db.get_database_backend(),
        format!(
            "UPDATE agentic_runs SET error_message = 'claimed 3 times; dead-lettered' \
             WHERE id = '{run_id}'"
        ),
    ))
    .await
    .expect("record the queue's reason");
    end_task(&db, run_id, "dead").await;
    let (_, json) = poll(&w, run_id).await;
    assert_eq!(
        json["run"]["error"],
        format!("{LOST}: claimed 3 times; dead-lettered"),
        "{json}"
    );
}

/// Run `sql` against the run's row (`{run_id}` is substituted).
async fn exec(db: &DatabaseConnection, sql: &str, run_id: Uuid) -> u64 {
    db.execute_raw(Statement::from_string(
        db.get_database_backend(),
        sql.replace("{run_id}", &run_id.to_string()),
    ))
    .await
    .expect(sql)
    .rows_affected()
}

/// The queue's purge (`purge_old_terminal_tasks`) deleted the run's ended task.
async fn purge_task(db: &DatabaseConnection, run_id: Uuid) {
    let purged = exec(
        db,
        "DELETE FROM agentic_task_queue WHERE task_id = '{run_id}'",
        run_id,
    )
    .await;
    assert_eq!(purged, 1, "the start route queued the task");
}

/// The run was queued `hours` ago.
async fn queued_ago(db: &DatabaseConnection, run_id: Uuid, hours: i64) {
    let sql = format!(
        "UPDATE decision_runs SET queued_at = now() - interval '{hours} hours' \
         WHERE run_id = '{{run_id}}'"
    );
    assert_eq!(exec(db, &sql, run_id).await, 1);
}

async fn status_of(db: &DatabaseConnection, run_id: Uuid) -> String {
    store::get_run(db, run_id).await.unwrap().unwrap().status
}

/// DE-11: a run whose ended task the queue has purged has no queue row to join. Past the
/// grace (`IN_FLIGHT_MAX_AGE_HOURS`) it is lost all the same, not `running` for good.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_lost_run_whose_task_was_purged_reads_failed() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    store::mark_running(&db, store::Claimant::no_claim(run_id))
        .await
        .unwrap();
    end_task(&db, run_id, "dead").await;
    purge_task(&db, run_id).await;
    queued_ago(&db, run_id, 7).await;
    let (status, json) = poll(&w, run_id).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["run"]["status"], "failed", "{json}");
    assert_eq!(json["run"]["error"], LOST);
}

/// Inside the grace a run with no queue row is left alone: the run and its task are written
/// in one transaction, so the grace is a margin, not a race the read must win.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_run_without_a_task_is_left_alone_inside_the_grace() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    store::mark_running(&db, store::Claimant::no_claim(run_id))
        .await
        .unwrap();
    purge_task(&db, run_id).await;
    queued_ago(&db, run_id, 5).await;
    let (_, json) = poll(&w, run_id).await;
    assert_eq!(json["run"]["status"], "running", "{json}");
}

/// DE-01: a lost claim writes nothing and the queue claims the task again. A task still
/// `queued` or `claimed` is live however old its run is, so neither a read nor the sweep
/// closes it.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_reclaimable_run_is_left_alone_however_old() {
    let (db, w) = setup().await;
    let run_id = started(&w, json!({ "mode": "optimize" })).await;
    store::mark_running(&db, store::Claimant::no_claim(run_id))
        .await
        .unwrap();
    queued_ago(&db, run_id, 30).await;
    for live in ["queued", "claimed"] {
        end_task(&db, run_id, live).await;
        let (_, json) = poll(&w, run_id).await;
        assert_eq!(json["run"]["status"], "running", "{live}: {json}");
        oxy_api_decision::decision::reconcile::sweep(&db)
            .await
            .unwrap();
        assert_eq!(status_of(&db, run_id).await, "running", "{live}: swept");
    }
}

/// DE-11: a comparison's sides are read without `read::load_run`; a lost side is closed on
/// that read too.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_comparisons_lost_side_reads_failed() {
    let (db, w) = setup().await;
    let uri = format!(
        "/projects/{}/decisions/{}/comparisons",
        w.workspace,
        seed::DECISION
    );
    let sides = json!({ "sides": [{ "name": "a", "hold": [] }, { "name": "b", "hold": [] }] });
    let (status, json) = call(Method::POST, &uri, Some(sides)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let id: Uuid = json["comparison_id"].as_str().unwrap().parse().unwrap();
    let lost: Uuid = json["runs"][0]["run_id"].as_str().unwrap().parse().unwrap();
    end_task(&db, lost, "dead").await;
    let runs = oxy_api_decision::decision::comparison::load(&db, w.workspace, id)
        .await
        .unwrap();
    let statuses: Vec<(Uuid, &str)> = runs.iter().map(|r| (r.run_id, r.status.as_str())).collect();
    assert_eq!(runs.len(), 2);
    for (run_id, status) in statuses {
        let want = if run_id == lost { "failed" } else { "queued" };
        assert_eq!(status, want, "{run_id}");
    }
}

/// DE-11: a backtest series' windows are read without `read::load_run`; a lost window is
/// closed on that read too.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_a_series_lost_window_reads_failed() {
    let (db, w) = setup().await;
    crate::decision_lifecycle::backtest::with_backtest(&db, &w).await;
    let day = |k: i64| (chrono::Utc::now().date_naive() - chrono::Duration::days(k)).to_string();
    let uri = format!(
        "/projects/{}/decisions/{}/backtests",
        w.workspace,
        seed::DECISION
    );
    let body = json!({ "window": { "start": day(18), "end": day(6) }, "every": "4d" });
    let (status, json) = call(Method::POST, &uri, Some(body)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let id: Uuid = json["series_id"].as_str().unwrap().parse().unwrap();
    let lost: Uuid = json["runs"][1]["run_id"].as_str().unwrap().parse().unwrap();
    end_task(&db, lost, "failed").await;
    let runs = oxy_api_decision::decision::backtest_series::load(&db, w.workspace, id)
        .await
        .unwrap();
    assert_eq!(runs.len(), 3);
    for r in &runs {
        let want = if r.run_id == lost { "failed" } else { "queued" };
        assert_eq!(r.status, want, "{}", r.run_id);
    }
}

/// DE-11: a lost run nobody reads is closed by the global driver's sweep, in every
/// workspace, through the surface's global tick.
#[tokio::test(flavor = "multi_thread")]
async fn decision_routes_the_sweep_closes_a_lost_run_nobody_reads() {
    let (db, w) = setup().await;
    let ended = started(&w, json!({ "mode": "optimize" })).await;
    let purged = started(&w, json!({ "mode": "optimize" })).await;
    let live = started(&w, json!({ "mode": "optimize" })).await;
    end_task(&db, ended, "dead").await;
    end_task(&db, purged, "completed").await;
    purge_task(&db, purged).await;
    queued_ago(&db, purged, 7).await;

    let ticks = oxy_api_decision::global_ticks();
    let sweep = ticks
        .iter()
        .find(|t| t.name == "decision_lost_run_sweep")
        .expect("the decision surface hands in its sweep");
    assert_eq!(
        sweep.pass,
        oxy_surface_core::seams::TickPass::AfterSchedules
    );
    let task_queue: std::sync::Arc<
        dyn agentic_core::task_queue::TaskQueue<sea_orm::DatabaseTransaction>,
    > = std::sync::Arc::new(agentic_runtime::orchestrator::task_queue::DurableTaskQueue);
    let deps = oxy_surface_core::seams::TickDeps {
        db: &db,
        task_queue: &task_queue,
    };
    let closed = (sweep.tick)(&deps, chrono::Utc::now()).await;
    assert!(closed >= 2, "closed {closed}");
    assert_eq!(status_of(&db, ended).await, "failed");
    assert_eq!(status_of(&db, purged).await, "failed");
    assert_eq!(
        status_of(&db, live).await,
        "queued",
        "a live task is left alone"
    );
}
