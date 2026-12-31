//! An app pipeline's run record over the real queue
//! (`agentic_runtime::pipeline_run_store`, `pipeline_schedule`; pipelines
//! design §5.2, §5.4): a fire creates a run and its first page or joins the
//! live run (a stalled one too), a committed page moves the run and
//! queues the next on the same transaction, a page queued twice is one task,
//! and a run ends once. Two requests sent together start one run, and the
//! status read (`pipeline_status_store`) finds the live and last runs and the
//! cron row. A failed page attempt is kept on its run as its latest page
//! error, and a queued page's row carries a policy the queue retries.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(pipeline_run_store_test)'

use std::collections::BTreeMap;

use agentic_core::pipeline_task::PipelinePageTask;
use agentic_core::task_queue::Enqueued;
use agentic_runtime::pipeline_run_store::{
    NewRun, PageCommit, PageError, PageSeed, Position, RunEnd, RunStart, commit_page_in, end_run,
    read_run, record_page_error, seed_page_in, start_incremental_run,
};
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait};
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

    fn page(&self, run_id: Uuid, resource: &str, page_seq: u32) -> PipelinePageTask {
        PipelinePageTask {
            app_id: self.app_id,
            env: "production".into(),
            pipeline: "github".into(),
            run_id,
            resource: resource.into(),
            chunk: 0,
            page_seq,
            epoch: 0,
        }
    }
}

async fn count(db: &DatabaseConnection, sql: &str, value: String) -> i64 {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        [value.into()],
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get("", "n")
    .unwrap()
}

/// Live page tasks of `run_id`.
async fn live_pages(db: &DatabaseConnection, run_id: Uuid) -> i64 {
    count(
        db,
        "SELECT count(*) AS n FROM agentic_task_queue q JOIN agentic_runs r ON r.id = q.run_id \
          WHERE q.queue_status IN ('queued', 'claimed') \
            AND r.metadata->>'pipeline_run_id' = $1",
        run_id.to_string(),
    )
    .await
}

async fn created(db: &DatabaseConnection, p: &Pipeline) -> Uuid {
    match start_incremental_run(db, &DurableTaskQueue, p.new_run())
        .await
        .unwrap()
    {
        RunStart::Created(id) => id,
        other => panic!("expected a new run, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_a_fire_creates_a_run_or_joins_the_live_one() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let run_id = created(&db, &p).await;
    let run = read_run(&db, run_id).await.unwrap().expect("the run");
    assert_eq!(run.status, "queued");
    assert_eq!(run.current_resource.as_deref(), Some("issues"));
    assert_eq!(run.current_page_seq, 0);
    assert_eq!(
        run.epochs_at_start,
        BTreeMap::from([("issues".into(), 0), ("pulls".into(), 0)])
    );
    assert_eq!(live_pages(&db, run_id).await, 1, "its first page is queued");

    let again = start_incremental_run(&db, &DurableTaskQueue, p.new_run())
        .await
        .unwrap();
    assert_eq!(again, RunStart::Coalesced(run_id));
    assert_eq!(
        live_pages(&db, run_id).await,
        1,
        "a joined fire queues nothing"
    );
    let joined = count(
        &db,
        "SELECT coalesced_fires::bigint AS n FROM pipeline_runs WHERE id = $1::uuid",
        run_id.to_string(),
    )
    .await;
    assert_eq!(joined, 1);

    let later = Pipeline {
        workspace_id: p.workspace_id,
        app_id: p.app_id,
        resources: p.resources.clone(),
    };
    let next_seq = {
        assert!(end_run(&db, run_id, RunEnd::succeeded()).await.unwrap());
        let second = created(&db, &later).await;
        read_run(&db, second).await.unwrap().unwrap().run_seq
    };
    assert!(next_seq > run.run_seq, "run_seq only goes up");
}

/// A fire never fails a stalled run: it coalesces into it, and the stall
/// sweeper (`pipeline_control_store`) settles it.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_a_fire_coalesces_into_a_stalled_run() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let run_id = created(&db, &p).await;
    // Its page dead-lettered, a while ago.
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue SET queue_status = 'dead' WHERE run_id IN \
           (SELECT id FROM agentic_runs WHERE metadata->>'pipeline_run_id' = $1)",
        [run_id.to_string().into()],
    ))
    .await
    .unwrap();
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE pipeline_runs SET created_at = now() - interval '5 minutes' WHERE id = $1",
        [run_id.into()],
    ))
    .await
    .unwrap();
    let start = start_incremental_run(&db, &DurableTaskQueue, p.new_run())
        .await
        .unwrap();
    assert_eq!(start, RunStart::Coalesced(run_id));
    assert_eq!(
        read_run(&db, run_id).await.unwrap().unwrap().status,
        "queued"
    );
}

/// A committed page moves the run and queues the next page on its
/// transaction; a page queued twice is one task; a run no longer live takes
/// no commit; a run ends once.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_a_commit_moves_the_run_and_queues_the_next_page() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let run_id = created(&db, &p).await;
    let next = p.page(run_id, "issues", 2);
    let rows = BTreeMap::from([("issues".to_string(), 3_i64)]);
    let load_id = Uuid::new_v4().to_string();
    let commit = |next| PageCommit {
        run_id,
        resource: "issues",
        chunk: 0,
        page_seq: 1,
        load_id: &load_id,
        task_id: None,
        rows: &rows,
        position: Position {
            resource: Some("issues".into()),
            chunk: None,
            page_seq: 1,
        },
        next,
        workspace_id: p.workspace_id,
        source_function: "pull-github",
    };
    let txn = db.begin().await.unwrap();
    assert!(
        commit_page_in(&txn, &DurableTaskQueue, commit(Some(&next)))
            .await
            .unwrap()
    );
    txn.commit().await.unwrap();
    let run = read_run(&db, run_id).await.unwrap().unwrap();
    assert_eq!(run.status, "running");
    assert_eq!((run.current_page_seq, run.pages_done), (1, 1));
    assert_eq!(run.rows_by_table.get("issues"), Some(&3));
    assert_eq!(live_pages(&db, run_id).await, 2, "page 1's and page 2's");

    // A reclaimed claim queuing page 2 again joins the one there.
    let txn = db.begin().await.unwrap();
    let seed = PageSeed {
        workspace_id: p.workspace_id,
        source_function: "pull-github",
        task: &next,
    };
    let again = seed_page_in(&txn, &DurableTaskQueue, seed).await.unwrap();
    txn.commit().await.unwrap();
    assert!(matches!(again, Enqueued::Joined { .. }), "{again:?}");
    assert_eq!(live_pages(&db, run_id).await, 2);

    // A rolled-back commit queues nothing.
    let txn = db.begin().await.unwrap();
    let third = p.page(run_id, "issues", 3);
    assert!(
        commit_page_in(&txn, &DurableTaskQueue, commit(Some(&third)))
            .await
            .unwrap()
    );
    txn.rollback().await.unwrap();
    assert_eq!(live_pages(&db, run_id).await, 2);

    let failed = RunEnd::failed("x", &"y".repeat(1000));
    assert!(end_run(&db, run_id, failed).await.unwrap());
    assert!(
        !end_run(&db, run_id, RunEnd::succeeded()).await.unwrap(),
        "a run ends once"
    );
    let text_len = count(
        &db,
        "SELECT length(error_text)::bigint AS n FROM pipeline_runs WHERE id = $1::uuid",
        run_id.to_string(),
    )
    .await;
    assert_eq!(text_len, 300);
    let txn = db.begin().await.unwrap();
    assert!(
        !commit_page_in(&txn, &DurableTaskQueue, commit(None))
            .await
            .unwrap(),
        "an ended run takes no commit"
    );
    txn.rollback().await.unwrap();
}

/// A page's root run carries its app scope (holds and pauses find it) and
/// its pipeline's concurrency group.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_a_page_root_carries_its_scope_and_group() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let run_id = created(&db, &p).await;
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT app_scope, app_function_name, concurrency_key, concurrency_max, source_type \
               FROM agentic_runs WHERE metadata->>'pipeline_run_id' = $1",
            [run_id.to_string().into()],
        ))
        .await
        .unwrap()
        .expect("the page's root");
    let scope: Option<String> = row.try_get("", "app_scope").unwrap();
    let function: Option<String> = row.try_get("", "app_function_name").unwrap();
    let key: Option<String> = row.try_get("", "concurrency_key").unwrap();
    let max: Option<i32> = row.try_get("", "concurrency_max").unwrap();
    let source_type: String = row.try_get("", "source_type").unwrap();
    assert!(scope.unwrap().contains(&p.app_id.to_string()));
    assert_eq!(function.as_deref(), Some("pull-github"));
    assert!(key.unwrap().contains("github"));
    assert_eq!(max, Some(1), "one page of a pipeline at a time");
    assert_eq!(source_type, "pipeline_page");
}

/// Two run requests sent together with no live run (a cron fire and a
/// manual run): one creates the run and its first page, the other joins it,
/// and neither fails on the one-live-run index.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_two_requests_sent_together_start_one_run() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    for _ in 0..5 {
        let p = Pipeline::new();
        let manual = NewRun {
            trigger: "manual",
            ..p.new_run()
        };
        let (a, b) = tokio::join!(
            start_incremental_run(&db, &DurableTaskQueue, p.new_run()),
            start_incremental_run(&db, &DurableTaskQueue, manual),
        );
        let (created, joined) = match (a.unwrap(), b.unwrap()) {
            (RunStart::Created(c), RunStart::Coalesced(j))
            | (RunStart::Coalesced(j), RunStart::Created(c)) => (c, j),
            other => panic!("one created and one joined, got {other:?}"),
        };
        assert_eq!(created, joined, "the joiner names the live run");
        assert_eq!(live_pages(&db, created).await, 1, "one first page");
        let runs = count(
            &db,
            "SELECT count(*) AS n FROM pipeline_runs WHERE app_id = $1::uuid",
            p.app_id.to_string(),
        )
        .await;
        assert_eq!(runs, 1);
    }
}

async fn exec(db: &DatabaseConnection, sql: &str, values: Vec<sea_orm::Value>) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .await
    .unwrap();
}

/// A failed run that wrote 7 rows to `issues`, then a live run and a live
/// rewind: `(failed, live, rewind)`.
async fn seed_status_runs(db: &DatabaseConnection, p: &Pipeline) -> (Uuid, Uuid, Uuid) {
    let first = created(db, p).await;
    let failed = RunEnd::failed("source_failed", "HTTP 502 from the source");
    assert!(end_run(db, first, failed).await.unwrap());
    exec(
        db,
        "UPDATE pipeline_runs SET rows_by_table = '{\"issues\": 7}' WHERE id = $1",
        vec![first.into()],
    )
    .await;
    let second = created(db, p).await;
    let rewind = Uuid::new_v4();
    exec(
        db,
        "INSERT INTO pipeline_runs \
           (id, workspace_id, app_id, environment, pipeline, kind, trigger, status, \
            epochs_at_start) \
         VALUES ($1, $2, $3, 'production', 'github', 'rewind', 'manual', 'queued', '{}')",
        vec![rewind.into(), p.workspace_id.into(), p.app_id.into()],
    )
    .await;
    (first, second, rewind)
}

/// The status read: live runs of every kind, the last ended run with its
/// error and rows, and a live control's id, in one environment only.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_status_reads_live_and_last_runs() {
    use agentic_runtime::pipeline_status_store::{live_control_id, pipeline_runs};

    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let target = (p.app_id, "production", "github");
    let empty = pipeline_runs(&db, target).await.unwrap();
    assert!(empty.live.is_empty() && empty.last.is_none());
    assert_eq!(live_control_id(&db, target).await.unwrap(), None);

    let (first, second, rewind) = seed_status_runs(&db, &p).await;
    let runs = pipeline_runs(&db, target).await.unwrap();
    let live: Vec<(Uuid, &str)> = runs.live.iter().map(|r| (r.id, r.kind.as_str())).collect();
    assert_eq!(live, [(second, "incremental"), (rewind, "rewind")]);
    let last = runs.last.expect("the failed run");
    assert_eq!((last.id, last.status.as_str()), (first, "failed"));
    assert_eq!(last.error_code.as_deref(), Some("source_failed"));
    assert_eq!(last.error_text.as_deref(), Some("HTTP 502 from the source"));
    assert_eq!(last.rows_by_table, BTreeMap::from([("issues".into(), 7)]));
    assert!(last.finished_at.is_some());
    assert_eq!(live_control_id(&db, target).await.unwrap(), Some(rewind));
    let other_env = pipeline_runs(&db, (p.app_id, "staging", "github"))
        .await
        .unwrap();
    assert!(other_env.live.is_empty() && other_env.last.is_none());
}

/// The cron row is found by its target, production's two-segment ref apart
/// from an environment's three.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_status_finds_the_cron_row_by_target() {
    use agentic_runtime::pipeline_schedule::PipelineScheduleRef;
    use agentic_runtime::pipeline_status_store::schedule_row;

    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let app = p.app_id.to_string();
    let sref = PipelineScheduleRef {
        app_id: &app,
        environment: None,
        pipeline: "github",
    };
    let found = schedule_row(&db, p.workspace_id, sref).await.unwrap();
    assert!(found.is_none());
    exec(
        &db,
        "INSERT INTO agentic_schedules \
           (id, workspace_id, name, target_kind, target_ref, cron_expr, timezone, enabled, \
            next_run_at, missed_runs, created_at, updated_at) \
         VALUES ($1, $2, $3, 'pipeline', $4, '0 * * * *', 'UTC', true, now(), 0, now(), now())",
        vec![
            Uuid::new_v4().to_string().into(),
            p.workspace_id.into(),
            sref.schedule_name().into(),
            sref.target_ref().into(),
        ],
    )
    .await;
    let row = schedule_row(&db, p.workspace_id, sref).await.unwrap();
    assert_eq!(row.expect("the cron row").cron_expr, "0 * * * *");
    let staging = PipelineScheduleRef {
        environment: Some("staging"),
        ..sref
    };
    let found = schedule_row(&db, p.workspace_id, staging).await.unwrap();
    assert!(found.is_none());
}

/// A failed page attempt is kept on its live run, where the status read
/// finds it (the run's own error stays empty while the page is retried); the
/// next attempt's failure replaces it; the run's failed end keeps it; a run
/// that succeeded takes none.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_a_failed_page_attempt_shows_on_its_run() {
    use agentic_runtime::pipeline_status_store::pipeline_runs;

    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let target = (p.app_id, "production", "github");
    let run_id = created(&db, &p).await;
    let first = PageError {
        code: "load_failed",
        text: "Destination error: connection reset",
        resource: "issues",
        attempt: Some(1),
    };
    assert!(record_page_error(&db, run_id, &first).await.unwrap());
    let runs = pipeline_runs(&db, target).await.unwrap();
    let live = &runs.live[0];
    assert_eq!(
        (live.status.as_str(), live.error_code.as_deref()),
        ("queued", None)
    );
    let shown = live.last_page_error.clone().expect("the page's error");
    assert_eq!(
        (
            shown.code.as_str(),
            shown.text.as_deref(),
            shown.resource.as_deref(),
            shown.attempt
        ),
        (
            "load_failed",
            Some("Destination error: connection reset"),
            Some("issues"),
            Some(1)
        )
    );

    let long = "y".repeat(1_000);
    let sixth = PageError {
        text: &long,
        attempt: Some(6),
        ..first
    };
    assert!(record_page_error(&db, run_id, &sixth).await.unwrap());
    assert!(
        end_run(&db, run_id, RunEnd::failed("load_failed", "x"))
            .await
            .unwrap()
    );
    let last = pipeline_runs(&db, target)
        .await
        .unwrap()
        .last
        .expect("the failed run");
    let shown = last.last_page_error.expect("kept on the failed run");
    assert_eq!(shown.attempt, Some(6));
    assert_eq!(shown.text.map(|t| t.chars().count()), Some(300), "capped");
    assert_eq!(last.error_code.as_deref(), Some("load_failed"));

    let done = created(&db, &p).await;
    assert!(end_run(&db, done, RunEnd::succeeded()).await.unwrap());
    assert!(
        !record_page_error(&db, done, &first).await.unwrap(),
        "a succeeded run takes none"
    );
}

/// The row a page is queued with carries the page policy, and read under its
/// claim as the queue reads it, a retryable failure is retried after 5 s and a
/// refusal is not. Another claim reads nothing.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_a_queued_page_carries_a_policy_the_queue_retries() {
    use oxy_airconductor::crud::claimed_retry_state;

    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let run_id = created(&db, &p).await;
    let task_id: String = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT q.task_id FROM agentic_task_queue q JOIN agentic_runs r ON r.id = q.run_id \
              WHERE r.metadata->>'pipeline_run_id' = $1",
            [run_id.to_string().into()],
        ))
        .await
        .unwrap()
        .expect("the page's queue row")
        .try_get("", "task_id")
        .unwrap();
    exec(
        &db,
        "UPDATE agentic_task_queue SET queue_status = 'claimed', worker_id = 'w1', \
           claim_epoch = 7, claimed_at = now() WHERE task_id = $1",
        vec![task_id.clone().into()],
    )
    .await;
    let state = claimed_retry_state(&db, &task_id, Some(7))
        .await
        .unwrap()
        .expect("the claim reads its row");
    assert_eq!(state.attempts(), 1);
    assert_eq!(
        state.next_delay("[pipeline:retry] load_failed: Destination error: x"),
        Some(std::time::Duration::from_secs(5))
    );
    assert_eq!(state.next_delay("state_conflict: x"), None);
    assert!(
        claimed_retry_state(&db, &task_id, Some(8))
            .await
            .unwrap()
            .is_none()
    );
}

/// A page that fails once and commits on its retry leaves a run that
/// recovered: the commit clears the page error on the same transaction, so
/// the status shows none. A rolled-back commit clears nothing.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_a_page_that_commits_on_its_retry_clears_the_error() {
    use agentic_runtime::pipeline_status_store::pipeline_runs;

    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let target = (p.app_id, "production", "github");
    let run_id = created(&db, &p).await;
    let failed_once = PageError {
        code: "load_failed",
        text: "Destination error: connection reset",
        resource: "issues",
        attempt: Some(1),
    };
    assert!(record_page_error(&db, run_id, &failed_once).await.unwrap());
    let rows = BTreeMap::from([("issues".to_string(), 3_i64)]);
    let load_id = Uuid::new_v4().to_string();
    let commit = || PageCommit {
        run_id,
        resource: "issues",
        chunk: 0,
        page_seq: 1,
        load_id: &load_id,
        task_id: None,
        rows: &rows,
        position: Position {
            resource: None,
            chunk: None,
            page_seq: 0,
        },
        next: None,
        workspace_id: p.workspace_id,
        source_function: "pull-github",
    };

    let txn = db.begin().await.unwrap();
    assert!(
        commit_page_in(&txn, &DurableTaskQueue, commit())
            .await
            .unwrap()
    );
    txn.rollback().await.unwrap();
    let live = pipeline_runs(&db, target).await.unwrap().live;
    assert!(
        live[0].last_page_error.is_some(),
        "a rolled-back commit clears nothing"
    );

    let txn = db.begin().await.unwrap();
    assert!(
        commit_page_in(&txn, &DurableTaskQueue, commit())
            .await
            .unwrap()
    );
    txn.commit().await.unwrap();
    let live = pipeline_runs(&db, target).await.unwrap().live;
    assert_eq!(live[0].status, "running");
    assert_eq!(
        live[0].last_page_error, None,
        "the retry committed: no error shown"
    );
    assert!(end_run(&db, run_id, RunEnd::succeeded()).await.unwrap());
    let last = pipeline_runs(&db, target)
        .await
        .unwrap()
        .last
        .expect("the run");
    assert_eq!(
        (last.status.as_str(), last.last_page_error),
        ("succeeded", None)
    );
}

/// A page whose token fired asks whether it still holds its row: under the
/// execution limit the row stays claimed under the attempt's epoch (it
/// settles); a newer claim of the page, or a Stop that cancels the row, is
/// not its row any more (it reports cancelled and writes nothing).
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_a_stop_is_told_apart_from_the_execution_limit() {
    use oxy_airconductor::crud::{cancel_queued_task, claimed_retry_state};

    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let p = Pipeline::new();
    let run_id = created(&db, &p).await;
    let task_id: String = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT q.task_id FROM agentic_task_queue q JOIN agentic_runs r ON r.id = q.run_id \
              WHERE r.metadata->>'pipeline_run_id' = $1",
            [run_id.to_string().into()],
        ))
        .await
        .unwrap()
        .expect("the page's queue row")
        .try_get("", "task_id")
        .unwrap();
    let claim = |epoch: i64| {
        exec(
            &db,
            "UPDATE agentic_task_queue SET queue_status = 'claimed', worker_id = 'w1', \
               claim_epoch = $2, claimed_at = now() WHERE task_id = $1",
            vec![task_id.clone().into(), epoch.into()],
        )
    };
    let held = |epoch: i64| {
        let (db, task_id) = (db.clone(), task_id.clone());
        async move {
            claimed_retry_state(&db, &task_id, Some(epoch))
                .await
                .unwrap()
                .is_some()
        }
    };
    claim(3).await;
    assert!(
        held(3).await,
        "the limit's stop leaves the row claimed: settle"
    );
    claim(4).await;
    assert!(
        !held(3).await,
        "a newer claim took the row: the stale attempt stops"
    );
    cancel_queued_task(&db, &task_id).await.unwrap();
    assert!(!held(4).await, "a Stop cancels the row");
}
