//! The forecast history backfill against a real Postgres and the durable run queue: the
//! route's start refuses a monitor that does not record, and a backfill of 2 origins queues
//! one `metric_monitor_backfill` task, which queues one `airdynamic_record` command per
//! origin for a one-segment monitor. Own database per test through `common::fresh_db`.

use std::sync::Arc;

use agentic_core::delegation::{NO_CLAIM, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use agentic_core::task_kind::{AIRDYNAMIC_RECORD_SOURCE_TYPE, METRIC_MONITOR_BACKFILL_SOURCE_TYPE};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_api_metric_monitoring::metric_anomalies::start_backfill;
use oxy_api_metric_monitoring::monitor_backfill::MonitorBackfillExecutor;
use oxy_metric_monitoring::backfill::BackfillRequest;
use oxy_surface_core::decision_ports::WorkspaceSemantics;
use sea_orm::{DatabaseConnection, DbBackend, FromQueryResult, Statement};
use serde_json::Value;
use uuid::Uuid;

use crate::airdynamic_record::{Warehouse, seed_workspace};

/// Store 7's series, one segment; `record` says whether it records forecasts.
fn config(record: bool) -> oxy_metric_monitoring::MonitorConfig {
    let value = serde_json::json!({
        "record_forecasts": record,
        "monitors": [{
            "measure": "x.y",
            "time_dimension": "x.t",
            "seasonality": [7],
            "label": "store 7",
            "filters": [{ "member": "x.store", "values": ["7"] }],
        }],
    });
    oxy_metric_monitoring::from_definition(value).expect("the file parses")
}

/// The workspace's semantic model in system mode: the fake warehouse.
struct Semantics;

#[async_trait::async_trait]
impl WorkspaceSemantics for Semantics {
    async fn system_runner(
        &self,
        _: &DatabaseConnection,
        _: Uuid,
    ) -> Result<Arc<dyn MetricTreeRunner>, String> {
        Ok(Arc::new(Warehouse))
    }
}

#[derive(Debug, FromQueryResult)]
struct Queued {
    run_id: String,
    spec: Value,
}

async fn queued(db: &DatabaseConnection, workspace_id: Uuid, kind: &str) -> Vec<Queued> {
    Queued::find_by_statement(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT q.run_id, q.spec FROM agentic_task_queue q JOIN agentic_runs r ON r.id = q.run_id \
         WHERE q.spec->>'kind' = $1 AND r.workspace_id = $2",
        [kind.into(), workspace_id.into()],
    ))
    .all(db)
    .await
    .expect("read the queue")
}

#[tokio::test]
async fn the_route_refuses_a_monitor_that_does_not_record() {
    let (db, _url) = crate::common::fresh_db(crate::common::Schema::All).await;
    let ws = seed_workspace(&db).await;
    let queue = crate::durable_run_queue::run_queue_arc();
    let err = start_backfill(
        &db,
        queue.as_ref(),
        ws,
        &config(false),
        BackfillRequest::new("store 7"),
    )
    .await
    .expect_err("a silent monitor has nothing to backfill");
    assert_eq!(err.into_response().status(), StatusCode::BAD_REQUEST);
    let mut past_cap = BackfillRequest::new("store 7");
    past_cap.ahead = 29;
    let err = start_backfill(&db, queue.as_ref(), ws, &config(true), past_cap)
        .await
        .expect_err("past the cap");
    assert_eq!(err.into_response().status(), StatusCode::BAD_REQUEST);
    let err = start_backfill(
        &db,
        queue.as_ref(),
        ws,
        &config(true),
        BackfillRequest::new("nope"),
    )
    .await
    .expect_err("no such monitor");
    assert_eq!(err.into_response().status(), StatusCode::NOT_FOUND);
    assert!(
        queued(&db, ws, METRIC_MONITOR_BACKFILL_SOURCE_TYPE)
            .await
            .is_empty(),
        "a refused backfill queues nothing"
    );
}

#[tokio::test]
async fn a_backfill_of_two_origins_queues_one_task_that_records_each() {
    let (db, _url) = crate::common::fresh_db(crate::common::Schema::All).await;
    let ws = seed_workspace(&db).await;
    let queue = crate::durable_run_queue::run_queue_arc();
    let mut req = BackfillRequest::new("store 7");
    req.origins = 2;
    req.ahead = 3;
    let task_id = start_backfill(&db, queue.as_ref(), ws, &config(true), req.clone())
        .await
        .expect("the backfill is queued");
    let again = start_backfill(&db, queue.as_ref(), ws, &config(true), req)
        .await
        .expect("a second start joins the live one");
    assert_eq!(again, task_id);

    let tasks = queued(&db, ws, METRIC_MONITOR_BACKFILL_SOURCE_TYPE).await;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    assert_eq!(tasks[0].run_id, task_id);
    let spec: TaskSpec = serde_json::from_value(tasks[0].spec.clone()).unwrap();

    let executor = MonitorBackfillExecutor {
        db: db.clone(),
        semantics: Arc::new(Semantics),
        queue,
    };
    let assignment = TaskAssignment {
        task_id: task_id.clone(),
        parent_task_id: None,
        run_id: task_id,
        spec,
        policy: Some(oxy_metric_monitoring::backfill::backfill_policy()),
        claim_epoch: NO_CLAIM,
    };
    let mut task = executor.execute(assignment).await.expect("the task starts");
    let outcome = task.outcomes.recv().await.expect("a terminal outcome");
    let TaskOutcome::Done { answer, metadata } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        answer,
        "1 of 1 segments recorded over 2 origins; skipped (segment, origin) pairs: 0 failed \
         scans, 0 forward-fit failures, 0 warming up; 2 record commands, 6 rows; queued 2",
        "the run answers what it recorded"
    );
    let counts = &metadata.expect("metadata")["backfill"];
    assert_eq!(
        (&counts["segments_recorded"], &counts["rows"]),
        (&serde_json::json!(1), &serde_json::json!(6)),
        "{counts}"
    );

    let records = queued(&db, ws, AIRDYNAMIC_RECORD_SOURCE_TYPE).await;
    assert_eq!(records.len(), 2, "one command per origin: {records:?}");
    let mut issued: Vec<i64> = records
        .iter()
        .map(|r| r.spec["payload"]["issued_at_us"].as_i64().unwrap())
        .collect();
    issued.sort();
    assert_eq!(issued[1] - issued[0], 7 * 86_400_000_000, "a week apart");
    for r in &records {
        let rows = r.spec["payload"]["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3, "the steps ahead, no hold-out");
        assert!(rows.iter().all(|row| row["issued_at_us"].is_null()));
    }
}
