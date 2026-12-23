//! A monitor with `record_forecasts: true` as an Airdynamic producer, against
//! a real Postgres and the durable run queue: the scheduled scan's path
//! (`OxyMonitoring::scan`) queues `airdynamic_record` tasks, a monitor without
//! the flag queues none, and the same command queued twice while live is one
//! task (R15, A6).
//!
//! The scheduled scan reads the real clock itself, so the fake warehouse dates
//! its buckets from the window the scan asks for, never from a clock of its
//! own. Own database per test through `common::fresh_db`.

use std::sync::Arc;

use agentic_core::task_kind::AIRDYNAMIC_RECORD_SOURCE_TYPE;
use chrono::{Duration, NaiveDate, Utc};
use entity::workspaces::WorkspaceStatus;
use entity::{organizations, workspaces};
use oxy_airlayer_compat::monitoring::{MonitorConfigAt, ScanRequest};
use oxy_airlayer_compat::{MetricTreeRunner, MetricTreeRunnerError};
use oxy_metric_monitoring::airdynamic_record::{commands, enqueue_records};
use sea_orm::ActiveValue::Set;
use sea_orm::{ActiveModelTrait, DatabaseConnection, DbBackend, FromQueryResult, Statement};
use serde_json::Value;
use uuid::Uuid;

/// Daily buckets with a weekly shape, ending the day before the requested
/// window's end.
pub(crate) struct Warehouse;

#[async_trait::async_trait]
impl MetricTreeRunner for Warehouse {
    async fn load_layer(
        &self,
    ) -> Result<oxy_airlayer_compat::SemanticLayer, MetricTreeRunnerError> {
        Err(MetricTreeRunnerError::LayerLoad("unused".into()))
    }
    async fn list_databases(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        vec![]
    }
    async fn run_explain(
        &self,
        _: String,
        _: String,
        _: (String, String),
        _: (String, String),
        _: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
        _: oxy_airlayer_compat::engine::metric_tree_ops::ExplainConfig,
    ) -> Result<oxy_airlayer_compat::engine::metric_tree_ops::ExplainResult, MetricTreeRunnerError>
    {
        // bca: suppress(nargs) -- the MetricTreeRunner trait fixes this signature
        Err(MetricTreeRunnerError::Op("unused".into()))
    }
    async fn run_opportunity(
        &self,
        _: String,
        _: String,
        _: (String, String),
        _: oxy_airlayer_compat::engine::metric_tree_ops::BenchmarkStatistic,
    ) -> Result<
        oxy_airlayer_compat::engine::metric_tree_ops::OpportunityResult,
        MetricTreeRunnerError,
    > {
        Err(MetricTreeRunnerError::Op("unused".into()))
    }
    async fn get_dimension_values(
        &self,
        _: String,
        _: String,
        _: u32,
    ) -> Result<Vec<String>, MetricTreeRunnerError> {
        Ok(vec![])
    }
    async fn run_time_series(
        &self,
        _: String,
        _: String,
        _: String,
        (_, end): (String, String),
        _: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
        _: Option<String>,
    ) -> Result<Vec<(String, f64)>, MetricTreeRunnerError> {
        // bca: suppress(nargs) -- the MetricTreeRunner trait fixes this signature
        // The window's exclusive end is the scan's own "today", from the one
        // clock reading the scan took: no second reading to disagree with it
        // around midnight.
        let today = NaiveDate::parse_from_str(&end, "%Y-%m-%d")
            .map_err(|e| MetricTreeRunnerError::Op(e.to_string()))?;
        Ok((1..=90)
            .rev()
            .map(|back| {
                let day = today - Duration::days(back);
                let i = (90 - back) as usize;
                let season = 10.0 * (2.0 * std::f64::consts::PI * (i % 7) as f64 / 7.0).sin();
                let wobble = ((i * 37 % 11) as f64 - 5.0) * 0.4;
                (day.format("%Y-%m-%d").to_string(), 100.0 + season + wobble)
            })
            .collect())
    }
}

pub(crate) async fn seed_workspace(db: &DatabaseConnection) -> Uuid {
    let now = Utc::now().fixed_offset();
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org_id),
        name: Set("record-org".into()),
        slug: Set(format!("record-{}", org_id.simple())),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    let workspace_id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: Set(workspace_id),
        name: Set("record-ws".into()),
        created_at: Set(now),
        updated_at: Set(now),
        org_id: Set(Some(org_id)),
        status: Set(WorkspaceStatus::Ready),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    workspace_id
}

#[derive(Debug, FromQueryResult)]
struct Queued {
    source_type: Option<String>,
    metadata: Option<Value>,
    policy: Option<Value>,
    payload: Value,
}

async fn queued(db: &DatabaseConnection, workspace_id: Uuid) -> Vec<Queued> {
    Queued::find_by_statement(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT r.source_type, r.metadata, q.policy, q.spec->'payload' AS payload \
         FROM agentic_task_queue q JOIN agentic_runs r ON r.id = q.run_id \
         WHERE q.spec->>'kind' = $1 AND r.workspace_id = $2",
        [AIRDYNAMIC_RECORD_SOURCE_TYPE.into(), workspace_id.into()],
    ))
    .all(db)
    .await
    .expect("read the queue")
}

/// One store's series: its rows name the entity `{x.store: 7}` (an ungrouped monitor with no
/// filter names none, and records nothing).
const MONITOR: &str = concat!(
    "monitors:\n  - measure: x.y\n    time_dimension: x.t\n    seasonality: [7]\n",
    "    filters: [{ member: x.store, values: [\"7\"] }]\n",
);

async fn scan(db: &DatabaseConnection, workspace_id: Uuid, yaml: &str) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".monitor.yml");
    std::fs::write(&path, yaml).unwrap();
    let adapters =
        oxy_metric_monitoring::monitoring::adapters(crate::durable_run_queue::run_queue_arc());
    adapters
        .scan(
            Arc::new(Warehouse),
            db,
            ScanRequest {
                workspace_id,
                granularity: "day",
                config: MonitorConfigAt::File(&path),
            },
        )
        .await
        .expect("the scan succeeds");
}

#[tokio::test]
async fn a_recording_scan_enqueues_and_a_silent_one_does_not() {
    let (db, _url) = crate::common::fresh_db(crate::common::Schema::All).await;

    let silent = seed_workspace(&db).await;
    scan(&db, silent, MONITOR).await;
    assert!(queued(&db, silent).await.is_empty(), "no flag, no record");

    let recording = seed_workspace(&db).await;
    scan(
        &db,
        recording,
        &format!("record_forecasts: true\n{MONITOR}"),
    )
    .await;
    let tasks = queued(&db, recording).await;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    let task = &tasks[0];
    assert_eq!(
        task.source_type.as_deref(),
        Some(AIRDYNAMIC_RECORD_SOURCE_TYPE)
    );
    assert_eq!(
        task.metadata.as_ref().and_then(|m| m.get("trigger")),
        Some(&Value::from("monitor_scan"))
    );
    assert_eq!(
        task.policy
            .as_ref()
            .map(|p| p["retry"]["max_retries"].clone()),
        Some(Value::from(6))
    );
    assert_eq!(task.payload["producer"], "anomaly_monitor");
    assert_eq!(task.payload["grain"]["timezone"], "UTC");
    let rows = task.payload["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 7 + 7, "the hold-out week and the week ahead");
}

/// The same commands queued twice while the first tasks are live join them:
/// each command is one task, and the duplicate's run row is rolled back.
#[tokio::test]
async fn the_same_commands_queued_twice_are_one_task_each() {
    let (db, _url) = crate::common::fresh_db(crate::common::Schema::All).await;
    let workspace = seed_workspace(&db).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".monitor.yml");
    std::fs::write(&path, format!("record_forecasts: true\n{MONITOR}")).unwrap();
    let now = Utc::now();
    let scanned = oxy_metric_monitoring::scan_workspace(
        Arc::new(Warehouse),
        &path,
        now,
        oxy_metric_monitoring::ScanScope::all(),
        &Default::default(),
    )
    .await
    .unwrap();
    let cmds = commands(workspace, &scanned.outcomes, now);
    assert_eq!(cmds.len(), 1);

    let queue = &*crate::durable_run_queue::RUN_QUEUE;
    enqueue_records(&db, queue, cmds.clone()).await;
    enqueue_records(&db, queue, cmds).await;
    assert_eq!(queued(&db, workspace).await.len(), 1);
    let runs = Queued::find_by_statement(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT source_type, metadata, NULL::jsonb AS policy, '{}'::jsonb AS payload \
         FROM agentic_runs WHERE workspace_id = $1 AND source_type = $2",
        [workspace.into(), AIRDYNAMIC_RECORD_SOURCE_TYPE.into()],
    ))
    .all(&db)
    .await
    .unwrap();
    assert_eq!(runs.len(), 1, "the joined submit left no run behind");
}
