//! An app pipeline's control runs and its stall sweeper over the real queue
//! (`agentic_runtime::pipeline_control_store`; pipelines design §8.1,
//! §11.10): a request is a row and a task in one transaction, a second while
//! one is live is refused, the finish supersedes the live runs once, and the
//! sweeper re-queues a stalled run's next page once, fails it when that page
//! stalls too, and supersedes it when its epoch moved. A request whose task
//! was lost is ended, and the stall sweep never touches a request. Two
//! requests sent together queue one, and runs or requests whose task is still
//! live never fill a sweep's batch.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(pipeline_control_store_test)'

use agentic_core::pipeline_task::PipelineControlAction;
use agentic_runtime::pipeline_control_store::{
    ControlStart, NewControl, SweepSource, Swept, end_lost_controls, finish_control_in,
    read_control, stalled_runs, start_control_run, sweep_one,
};
use agentic_runtime::pipeline_run_store::{NewRun, RunStart, read_run, start_incremental_run};
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait};
use serde_json::json;
use uuid::Uuid;

use crate::queue_support::test_db;

struct Pipeline {
    workspace_id: Uuid,
    app_id: Uuid,
    resources: Vec<String>,
}

impl Pipeline {
    fn new() -> Self {
        Self {
            workspace_id: Uuid::new_v4(),
            app_id: Uuid::new_v4(),
            resources: vec!["issues".into(), "pulls".into()],
        }
    }

    fn new_run(&self) -> NewRun<'_> {
        NewRun {
            workspace_id: self.workspace_id,
            app_id: self.app_id,
            environment: "production",
            pipeline: "github",
            trigger: "scheduled",
            resources: &self.resources,
            source_function: "pull-github",
        }
    }

    fn control<'a>(
        &'a self,
        action: PipelineControlAction,
        resources: &'a [String],
        cursor: Option<&'a serde_json::Value>,
    ) -> NewControl<'a> {
        NewControl {
            workspace_id: self.workspace_id,
            app_id: self.app_id,
            environment: "production",
            pipeline: "github",
            action,
            trigger: "manual",
            resources,
            cursor,
            source_function: "pull-github",
        }
    }
}

async fn exec(db: &DatabaseConnection, sql: &str, id: Uuid) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        [id.into()],
    ))
    .await
    .unwrap();
}

/// Live queue tasks whose run carries `pipeline_run_id`.
async fn live_tasks(db: &DatabaseConnection, run_id: Uuid) -> i64 {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT count(*) AS n FROM agentic_task_queue q JOIN agentic_runs r ON r.id = q.run_id \
          WHERE q.queue_status IN ('queued', 'claimed') \
            AND r.metadata->>'pipeline_run_id' = $1",
        [run_id.to_string().into()],
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get("", "n")
    .unwrap()
}

/// A request is a row and its task; a second while it is live is refused;
/// the finish ends it once and supersedes the live incremental run.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_control_store_test_a_request_runs_once_and_supersedes_the_live_run() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let RunStart::Created(incremental) = start_incremental_run(&db, &DurableTaskQueue, p.new_run())
        .await
        .unwrap()
    else {
        panic!("a new run");
    };
    let named = vec!["pulls".to_string()];
    let cursor = json!({ "since": "2026-01-01" });
    let ControlStart::Queued(id) = start_control_run(
        &db,
        &DurableTaskQueue,
        p.control(PipelineControlAction::Rewind, &named, Some(&cursor)),
    )
    .await
    .unwrap() else {
        panic!("queued");
    };
    assert_eq!(live_tasks(&db, id).await, 1, "one control task");
    let again = start_control_run(
        &db,
        &DurableTaskQueue,
        p.control(PipelineControlAction::Reset, &p.resources, None),
    )
    .await
    .unwrap();
    assert_eq!(again, ControlStart::Busy(id));

    let request = read_control(&db, id).await.unwrap().unwrap();
    assert_eq!(request.run.kind, "rewind");
    assert_eq!(request.resources, named);
    assert_eq!(request.cursor, Some(cursor));

    let txn = db.begin().await.unwrap();
    let superseded = finish_control_in(&txn, &request, &[]).await.unwrap();
    txn.commit().await.unwrap();
    assert_eq!(superseded, Some(vec![incremental]));
    let old = read_run(&db, incremental).await.unwrap().unwrap();
    assert_eq!(old.status, "superseded");
    assert_eq!(
        read_run(&db, id).await.unwrap().unwrap().status,
        "succeeded"
    );
    // A retry of the finished task changes nothing.
    let txn = db.begin().await.unwrap();
    assert_eq!(finish_control_in(&txn, &request, &[]).await.unwrap(), None);
    txn.rollback().await.unwrap();
}

/// A reset's row keeps the tables it dropped; with no cursor a rewind clears.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_control_store_test_a_reset_records_its_dropped_tables() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let ControlStart::Queued(id) = start_control_run(
        &db,
        &DurableTaskQueue,
        p.control(PipelineControlAction::Reset, &p.resources, None),
    )
    .await
    .unwrap() else {
        panic!("queued");
    };
    let request = read_control(&db, id).await.unwrap().unwrap();
    assert_eq!(request.cursor, None);
    let txn = db.begin().await.unwrap();
    let dropped = vec!["issues".to_string(), "issues__aw_next".to_string()];
    finish_control_in(&txn, &request, &dropped).await.unwrap();
    txn.commit().await.unwrap();
    let run = read_run(&db, id).await.unwrap().unwrap();
    assert_eq!(
        run.rows_by_table.keys().cloned().collect::<Vec<_>>(),
        dropped
    );
}

/// A run idle past the threshold with no live page is re-queued once, and
/// failed when that page stalls too.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_control_store_test_the_sweeper_settles_a_stalled_run() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let RunStart::Created(run_id) = start_incremental_run(&db, &DurableTaskQueue, p.new_run())
        .await
        .unwrap()
    else {
        panic!("a new run");
    };
    let source = || SweepSource {
        source_function: "pull-github",
        order: &p.resources,
    };
    let find = |db: DatabaseConnection| async move {
        stalled_runs(&db, &DurableTaskQueue, 500)
            .await
            .unwrap()
            .into_iter()
            .find(|s| s.run.id == run_id)
    };
    // A live page, or a run that moved recently, is not stalled.
    assert!(find(db.clone()).await.is_none());
    let dead = "UPDATE agentic_task_queue SET queue_status = 'dead' WHERE run_id IN \
                (SELECT id FROM agentic_runs WHERE metadata->>'pipeline_run_id' = $1::text)";
    exec(&db, dead, run_id).await;
    assert!(find(db.clone()).await.is_none(), "not idle long enough");
    let age = "UPDATE pipeline_runs SET created_at = now() - interval '20 minutes' WHERE id = $1";
    exec(&db, age, run_id).await;

    let stalled = find(db.clone()).await.expect("stalled");
    assert!(!stalled.swept_since_progress);
    let swept = sweep_one(&db, &DurableTaskQueue, &stalled, Some(source()))
        .await
        .unwrap();
    assert_eq!(swept, Swept::Requeued);
    assert_eq!(live_tasks(&db, run_id).await, 1, "the next page is queued");

    // That page dead-letters too, and time passes: the run fails.
    exec(&db, dead, run_id).await;
    let back = "UPDATE pipeline_runs SET swept_at = now() - interval '15 minutes' WHERE id = $1";
    exec(&db, back, run_id).await;
    let stalled = find(db.clone()).await.expect("stalled again");
    assert!(stalled.swept_since_progress);
    let swept = sweep_one(&db, &DurableTaskQueue, &stalled, Some(source()))
        .await
        .unwrap();
    assert_eq!(swept, Swept::Failed("stalled"));
    let run = read_run(&db, run_id).await.unwrap().unwrap();
    assert_eq!(run.status, "failed");
}

/// A stalled run whose epoch moved under it is superseded, and a run already
/// ended is left alone.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_control_store_test_the_sweeper_supersedes_a_run_an_epoch_overtook() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let source = || SweepSource {
        source_function: "pull-github",
        order: &p.resources,
    };
    let RunStart::Created(second) = start_incremental_run(&db, &DurableTaskQueue, p.new_run())
        .await
        .unwrap()
    else {
        panic!("a new run");
    };
    exec(
        &db,
        "UPDATE agentic_task_queue SET queue_status = 'dead' WHERE run_id IN \
           (SELECT id FROM agentic_runs WHERE metadata->>'pipeline_run_id' = $1::text)",
        second,
    )
    .await;
    exec(
        &db,
        "UPDATE pipeline_runs SET created_at = now() - interval '20 minutes', \
           epochs_at_start = '{\"issues\": 0, \"pulls\": 0}', current_resource = 'issues' \
         WHERE id = $1",
        second,
    )
    .await;
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO airway_workspace_pipeline_state \
           (workspace_id, pipeline_name, state, version, epoch, updated_at) \
         VALUES ($1, $2, '{}'::jsonb, 1, 1, now())",
        [
            p.workspace_id.into(),
            format!("app:{}/production/github/issues", p.app_id).into(),
        ],
    ))
    .await
    .unwrap();
    let stalled = stalled_runs(&db, &DurableTaskQueue, 500)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.run.id == second)
        .expect("stalled");
    let swept = sweep_one(&db, &DurableTaskQueue, &stalled, Some(source()))
        .await
        .unwrap();
    assert_eq!(swept, Swept::Superseded);
    assert_eq!(
        sweep_one(&db, &DurableTaskQueue, &stalled, None)
            .await
            .unwrap(),
        Swept::Gone
    );
}

/// An app delete removes its pipelines' state rows, runs and cron rows, in
/// every environment, and nothing of another app's.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_control_store_test_an_app_delete_removes_its_pipeline_rows() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (p, other) = (Pipeline::new(), Pipeline::new());
    for q in [&p, &other] {
        let _ = start_incremental_run(&db, &DurableTaskQueue, q.new_run())
            .await
            .unwrap();
        for env in ["production", "dev-acme"] {
            db.execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "INSERT INTO airway_workspace_pipeline_state \
                   (workspace_id, pipeline_name, state, version, epoch, updated_at) \
                 VALUES ($1, $2, '{}'::jsonb, 1, 0, now())",
                [
                    q.workspace_id.into(),
                    format!("app:{}/{env}/github/issues", q.app_id).into(),
                ],
            ))
            .await
            .unwrap();
        }
    }
    for q in [&p, &other] {
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO agentic_schedules \
               (id, name, target_kind, target_ref, cron_expr, next_run_at, created_at, updated_at) \
             VALUES ($1, 'github', 'pipeline', $2, '0 * * * *', now(), now(), now())",
            [
                Uuid::new_v4().to_string().into(),
                format!("{}/github", q.app_id).into(),
            ],
        ))
        .await
        .unwrap();
    }
    let deleted = agentic_runtime::pipeline_control_store::delete_app_pipelines_in(
        &db,
        p.workspace_id,
        p.app_id,
    )
    .await
    .unwrap();
    assert_eq!(
        (deleted.state_rows, deleted.runs, deleted.schedules),
        (2, 1, 1),
        "another app's cron row stays"
    );
    let left = |app: Uuid| {
        let db = db.clone();
        async move {
            let n: i64 = db
                .query_one_raw(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    "SELECT (SELECT count(*) FROM pipeline_runs WHERE app_id = $1) + \
                            (SELECT count(*) FROM airway_workspace_pipeline_state \
                              WHERE starts_with(pipeline_name, 'app:' || $1::text || '/')) AS n",
                    [app.into()],
                ))
                .await
                .unwrap()
                .unwrap()
                .try_get("", "n")
                .unwrap();
            n
        }
    };
    assert_eq!(left(p.app_id).await, 0);
    assert_eq!(left(other.app_id).await, 3, "another app keeps its rows");

    // A sandbox teardown removes that environment's rows alone.
    let deleted = agentic_runtime::pipeline_control_store::delete_environment_pipelines_in(
        &db,
        other.workspace_id,
        other.app_id,
        "dev-acme",
    )
    .await
    .unwrap();
    assert_eq!((deleted.state_rows, deleted.runs), (1, 0));
    assert_eq!(left(other.app_id).await, 2, "production keeps its rows");
}

/// A request whose task dead-lettered is ended `failed` once idle past the
/// threshold, so the next request is not refused for ever; one with a live
/// task is left, and the run sweep never picks a request up.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_control_store_test_a_lost_request_is_ended_and_a_live_one_is_not() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let id = queue_reset(&db, &p).await;
    let age = "UPDATE pipeline_runs SET created_at = now() - interval '20 minutes' WHERE id = $1";
    exec(&db, age, id).await;
    let ended = end_lost_controls(&db, &DurableTaskQueue, 500)
        .await
        .unwrap();
    assert!(!ended.contains(&id), "its task is still queued");
    let in_sweep = stalled_runs(&db, &DurableTaskQueue, 500).await.unwrap();
    assert!(
        in_sweep.iter().all(|s| s.run.id != id),
        "never a stalled run"
    );

    let dead = "UPDATE agentic_task_queue SET queue_status = 'dead' WHERE run_id IN \
                (SELECT id FROM agentic_runs WHERE metadata->>'pipeline_run_id' = $1::text)";
    exec(&db, dead, id).await;
    let ended = end_lost_controls(&db, &DurableTaskQueue, 500)
        .await
        .unwrap();
    assert!(ended.contains(&id));
    let run = read_run(&db, id).await.unwrap().unwrap();
    assert_eq!(run.status, "failed");
    // The next request is no longer refused.
    let next = queue_reset(&db, &p).await;
    assert_ne!(next, id);
}

async fn queue_reset(db: &DatabaseConnection, p: &Pipeline) -> Uuid {
    let new = p.control(PipelineControlAction::Reset, &p.resources, None);
    match start_control_run(db, &DurableTaskQueue, new).await.unwrap() {
        ControlStart::Queued(id) => id,
        ControlStart::Busy(_) => panic!("queued"),
    }
}

/// Two requests sent together: one is queued, the other refused with its
/// id, and the database refuses a second live control row outright.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_control_store_test_two_requests_sent_together_queue_one() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let named = vec!["pulls".to_string()];
    let (a, b) = tokio::join!(
        start_control_run(
            &db,
            &DurableTaskQueue,
            p.control(PipelineControlAction::Reset, &p.resources, None),
        ),
        start_control_run(
            &db,
            &DurableTaskQueue,
            p.control(PipelineControlAction::Rewind, &named, None),
        ),
    );
    let (queued, busy) = match (a.unwrap(), b.unwrap()) {
        (ControlStart::Queued(q), ControlStart::Busy(b))
        | (ControlStart::Busy(b), ControlStart::Queued(q)) => (q, b),
        other => panic!("one queued and one refused, got {other:?}"),
    };
    assert_eq!(queued, busy, "the refusal names the live request");
    assert_eq!(live_tasks(&db, queued).await, 1);

    let second = db
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO pipeline_runs \
               (id, workspace_id, app_id, environment, pipeline, kind, trigger, status, \
                epochs_at_start) \
             VALUES ($1, $2, $3, 'production', 'github', 'rewind', 'manual', 'queued', '{}')",
            [
                Uuid::new_v4().into(),
                p.workspace_id.into(),
                p.app_id.into(),
            ],
        ))
        .await;
    let err = second.expect_err("the index refuses a second live request");
    assert!(
        err.to_string().contains("pipeline_runs_one_live_control"),
        "{err}"
    );
}

/// Older than any other test's rows, so a sweep with a small limit reads
/// these first.
async fn age_years(db: &DatabaseConnection, id: Uuid, years: i32) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE pipeline_runs SET created_at = now() - make_interval(years => $2) WHERE id = $1",
        [id.into(), years.into()],
    ))
    .await
    .unwrap();
}

async fn end_runs(db: &DatabaseConnection, ids: &[Uuid]) {
    for id in ids {
        exec(
            db,
            "UPDATE pipeline_runs SET status = 'failed', finished_at = now() WHERE id = $1",
            *id,
        )
        .await;
    }
}

const DEAD: &str = "UPDATE agentic_task_queue SET queue_status = 'dead' WHERE run_id IN \
                    (SELECT id FROM agentic_runs WHERE metadata->>'pipeline_run_id' = $1::text)";

/// Runs whose page is still live (held, paused, in backoff) are older than a
/// stalled one and outnumber the limit: the sweep pages past them and still
/// finds the stalled run.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_control_store_test_held_runs_do_not_fill_the_sweep_batch() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let mut held = Vec::new();
    for _ in 0..3 {
        let p = Pipeline::new();
        let RunStart::Created(id) = start_incremental_run(&db, &DurableTaskQueue, p.new_run())
            .await
            .unwrap()
        else {
            panic!("a new run");
        };
        age_years(&db, id, 30).await;
        held.push(id);
    }
    let p = Pipeline::new();
    let RunStart::Created(stalled) = start_incremental_run(&db, &DurableTaskQueue, p.new_run())
        .await
        .unwrap()
    else {
        panic!("a new run");
    };
    exec(&db, DEAD, stalled).await;
    age_years(&db, stalled, 29).await;

    let found = stalled_runs(&db, &DurableTaskQueue, 2).await.unwrap();
    end_runs(&db, &held).await;
    end_runs(&db, &[stalled]).await;
    assert!(
        found.iter().all(|s| !held.contains(&s.run.id)),
        "a held run is not stalled"
    );
    assert_eq!(
        found.first().map(|s| s.run.id),
        Some(stalled),
        "the oldest real stall comes first"
    );
}

/// Requests whose task waits behind a held group outnumber the limit: the
/// sweep pages past them and still ends the lost one.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_control_store_test_waiting_requests_do_not_hide_a_lost_one() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let mut waiting = Vec::new();
    for _ in 0..3 {
        let p = Pipeline::new();
        let id = queue_reset(&db, &p).await;
        age_years(&db, id, 30).await;
        waiting.push(id);
    }
    let lost = queue_reset(&db, &Pipeline::new()).await;
    exec(&db, DEAD, lost).await;
    age_years(&db, lost, 29).await;

    // A limit of one: the sweep mutates, and must not end another test's
    // request. That test's own sweep may end this one first, so the run's
    // status is what is asserted.
    let ended = end_lost_controls(&db, &DurableTaskQueue, 1).await.unwrap();
    let still_waiting = {
        let mut live = 0;
        for id in &waiting {
            live += usize::from(read_run(&db, *id).await.unwrap().unwrap().is_live());
        }
        live
    };
    end_runs(&db, &waiting).await;
    assert!(ended.iter().all(|id| !waiting.contains(id)), "{ended:?}");
    assert_eq!(still_waiting, 3, "a request whose task waits is not lost");
    assert_eq!(read_run(&db, lost).await.unwrap().unwrap().status, "failed");
}
