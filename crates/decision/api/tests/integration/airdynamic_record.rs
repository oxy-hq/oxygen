//! A decision run with `record_forecasts: true` as an Airdynamic producer, on a real
//! database and the durable run queue: the run, inline or in its own process, closes `done`
//! and leaves `airdynamic_record` tasks holding its baseline's outputs; a queue that refuses
//! leaves the run `done` all the same. Plus the migration that gives the run its
//! `issued_at`.

use std::sync::Arc;

use agentic_core::delegation::TaskOutcome;
use agentic_core::run_queue::{NewRootRun, RequeuedRoot, RunQueue, RunQueueError};
use agentic_core::task_queue::{DedupeKey, Enqueued};
use oxy_airdynamic_wire::command::AIRDYNAMIC_RECORD_KIND;
use oxy_api_decision::decision::detail::NoDetailSink;
use oxy_api_decision::decision::{DecisionRunExecutor, Mode, RunEnvironment};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, FromQueryResult, Statement,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::common::{Schema, test_db_with};
use crate::decision_lifecycle::backtest::{
    backtest_definition, backtest_payload, readers, with_definition,
};
use crate::decision_lifecycle::fake::{FakeHost, Script};
use crate::decision_lifecycle::harness::{Lister, SKU_VIEW, executor, payload, row, run};
use crate::decision_lifecycle::isolation::isolated;
use crate::decision_lifecycle::seed::{self, World};

/// A world whose decision records its forecasts, with the queue's tables.
async fn recording_world() -> (DatabaseConnection, World) {
    let db = test_db_with(Schema::All).await;
    // SAFETY: nextest runs each test in its own process, before anything reads it.
    unsafe { std::env::set_var("OXY_DECISION_MAX_ROWS_PER_BATCH", "8") };
    let w = seed::world(&db).await;
    let mut def = seed::definition();
    def["record_forecasts"] = json!(true);
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "UPDATE decision_definitions SET definition = $1 WHERE revision_id = $2",
        [def.into(), w.revision.into()],
    ))
    .await
    .expect("flag the decision");
    (db, w)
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
        [AIRDYNAMIC_RECORD_KIND.into(), workspace_id.into()],
    ))
    .all(db)
    .await
    .expect("read the queue")
}

/// The run is `done`, pinned its `issued_at`, and queued one command of its baseline's
/// outputs: 2 entities × 4 steps × 2 outputs.
async fn assert_recorded(db: &DatabaseConnection, w: &World, run_id: Uuid) {
    let r = row(db, run_id).await;
    assert_eq!(r.status, "done", "{:?}", r.error);
    let issued = r
        .issued_at
        .expect("the run pinned when its inputs were read");
    let tasks = queued(db, w.workspace).await;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    let task = &tasks[0];
    assert_eq!(task.source_type.as_deref(), Some(AIRDYNAMIC_RECORD_KIND));
    assert_eq!(
        task.metadata.as_ref().and_then(|m| m.get("run_id")),
        Some(&json!(run_id))
    );
    assert_eq!(
        task.policy
            .as_ref()
            .map(|p| p["retry"]["max_retries"].clone()),
        Some(Value::from(6))
    );
    let cmd = &task.payload;
    assert_eq!(cmd["producer"], "decision_restock");
    assert_eq!(cmd["model_version"], json!(r.spec_hash));
    assert_eq!(cmd["issued_at_us"], json!(issued.timestamp_micros()));
    assert_eq!(cmd["grain"], json!({ "step": "day", "timezone": null }));
    let rows = cmd["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2 * 4 * 2, "{rows:?}");
    for row in rows {
        let series = row["series"].as_str().unwrap();
        assert!(["sold", "unmet"].contains(&series), "{series}");
        assert_eq!(row["at"]["kind"], "offset");
        // The bare `entities.key` qualified against the topic's view: a world's
        // `grain.entity` names the member, so a bare `sku` would route nowhere.
        let dims = row["dims"].as_object().unwrap();
        assert_eq!(dims.len(), 1, "{row}");
        assert!(dims[&format!("{SKU_VIEW}.sku")].is_string(), "{row}");
        assert_eq!(row["dist"]["levels"], json!([0.05, 0.5, 0.95]));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn migration_adds_a_nullable_issued_at() {
    let db = test_db_with(Schema::Central).await;
    let found = db
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT is_nullable, data_type FROM information_schema.columns \
             WHERE table_name = 'decision_runs' AND column_name = 'issued_at'",
        ))
        .await
        .unwrap()
        .expect("decision_runs.issued_at exists");
    let nullable: String = found.try_get("", "is_nullable").unwrap();
    let kind: String = found.try_get("", "data_type").unwrap();
    assert_eq!(nullable, "YES");
    assert_eq!(kind, "timestamp with time zone");
}

/// `record_forecasts: true` forces `keep_detail` (the payload asks for none) and the run
/// leaves its record task.
#[tokio::test(flavor = "multi_thread")]
async fn a_recording_evaluate_run_enqueues() {
    let (db, w) = recording_world().await;
    let run_id = seed::queue(&db, &w, "evaluate").await;
    let p = payload(&w, run_id, Mode::Evaluate);
    assert!(!p.keep_detail);
    let outcome = run(&executor(&db, &Arc::new(Script::default())), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert_recorded(&db, &w, run_id).await;
    // Recording forces the engine's detail, not the Airhouse write the payload did not ask for.
    assert_eq!(row(&db, run_id).await.detail_status, None);
}

/// The isolated path: the child writes the `done` row, so the child queues the records.
#[tokio::test(flavor = "multi_thread")]
async fn a_recording_isolated_run_enqueues() {
    let (db, w) = recording_world().await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    let outcome = run(&isolated(&db, "run", 2048), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert_recorded(&db, &w, run_id).await;
}

/// A backtest of a recording decision records nothing (hindsight); an unflagged decision's
/// evaluate run neither.
#[tokio::test(flavor = "multi_thread")]
async fn an_unflagged_run_enqueues_nothing() {
    let db = test_db_with(Schema::All).await;
    let w = seed::world(&db).await;
    let run_id = seed::queue(&db, &w, "evaluate").await;
    let outcome = run(
        &executor(&db, &Arc::new(Script::default())),
        &payload(&w, run_id, Mode::Evaluate),
    )
    .await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert!(queued(&db, w.workspace).await.is_empty());

    let mut def = backtest_definition();
    def["record_forecasts"] = json!(true);
    with_definition(&db, &w, def).await;
    let run_id = seed::queue(&db, &w, "backtest").await;
    let x = executor(&db, &Arc::new(Script::default())).with_series_readers(readers());
    let outcome = run(&x, &backtest_payload(&w, run_id)).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert_eq!(row(&db, run_id).await.status, "done");
    assert!(
        queued(&db, w.workspace).await.is_empty(),
        "a backtest is hindsight"
    );
}

/// A staging run of a recording decision records nothing: a staging host routes every side
/// effect somewhere safe.
#[tokio::test(flavor = "multi_thread")]
async fn a_staging_run_enqueues_nothing() {
    let (db, w) = recording_world().await;
    let run_id = seed::queue(&db, &w, "evaluate").await;
    let mut p = payload(&w, run_id, Mode::Evaluate);
    p.environment = RunEnvironment::Staging;
    let outcome = run(&executor(&db, &Arc::new(Script::default())), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert_eq!(row(&db, run_id).await.status, "done");
    assert!(queued(&db, w.workspace).await.is_empty());
}

/// A queue that refuses every submit.
struct Refusing;

#[async_trait::async_trait]
impl RunQueue<DatabaseTransaction> for Refusing {
    async fn submit_root(
        &self,
        _: &DatabaseTransaction,
        run: NewRootRun,
    ) -> Result<(), RunQueueError> {
        Err(refused(run.run_id))
    }

    async fn submit_root_once(
        &self,
        _: &DatabaseTransaction,
        run: NewRootRun,
        _: &DedupeKey,
    ) -> Result<Enqueued, RunQueueError> {
        Err(refused(run.run_id))
    }

    async fn resubmit_root(
        &self,
        _: &DatabaseTransaction,
        root: RequeuedRoot,
    ) -> Result<(), RunQueueError> {
        Err(refused(root.run_id))
    }

    async fn cancel_queued(
        &self,
        _: &DatabaseTransaction,
        run_id: &str,
    ) -> Result<u64, RunQueueError> {
        Err(refused(run_id.to_string()))
    }
}

fn refused(run_id: String) -> RunQueueError {
    RunQueueError {
        run_id,
        source: "the queue is down".into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_enqueue_leaves_the_run_done() {
    let (db, w) = recording_world().await;
    let x = DecisionRunExecutor::new(
        db.clone(),
        Arc::new(FakeHost(Arc::new(Script::default()))),
        Arc::new(NoDetailSink),
        Arc::new(Lister),
        crate::no_runtime::ports(),
    )
    .with_run_queue(Arc::new(Refusing));
    let run_id = seed::queue(&db, &w, "evaluate").await;
    let outcome = run(&x, &payload(&w, run_id, Mode::Evaluate)).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert_eq!(row(&db, run_id).await.status, "done");
    assert!(queued(&db, w.workspace).await.is_empty());
}
