//! An app pipeline's run record over the real queue
//! (`agentic_runtime::pipeline_run_store`, `pipeline_schedule`; pipelines
//! design §5.2, §5.4): a fire creates a run and its first page or joins the
//! live run, a stalled run is replaced, a committed page moves the run and
//! queues the next on the same transaction, a page queued twice is one task,
//! and a run ends once.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(pipeline_run_store_test)'

use std::collections::BTreeMap;

use agentic_core::pipeline_task::PipelinePageTask;
use agentic_core::task_queue::Enqueued;
use agentic_runtime::pipeline_run_store::{
    NewRun, PageCommit, PageSeed, Position, RunEnd, RunStart, commit_page_in, end_run, read_run,
    seed_page_in, start_incremental_run,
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

/// A live run with no live page past its grace is stalled: the next fire
/// fails it and starts a new one.
#[tokio::test(flavor = "multi_thread")]
async fn pipeline_run_store_test_a_stalled_run_is_replaced() {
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
    let RunStart::Created(second) = start_incremental_run(&db, &DurableTaskQueue, p.new_run())
        .await
        .unwrap()
    else {
        panic!("the stalled run is replaced");
    };
    assert_ne!(second, run_id);
    let old = read_run(&db, run_id).await.unwrap().unwrap();
    assert_eq!(old.status, "failed");
    assert_eq!(live_pages(&db, second).await, 1);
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
