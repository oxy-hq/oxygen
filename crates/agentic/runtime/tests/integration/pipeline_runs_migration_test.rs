//! What the `pipeline_runs` / `pipeline_pages` schema itself holds a writer to
//! (`CreatePipelineRuns`; pipelines design §5.6, §10): one live incremental and
//! one live backfill run per pipeline, a capped error line, and pages that go with their run. Nothing writes these tables yet, so the
//! schema is the whole contract phase 2c writes against.
//!
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(pipeline_runs_migration_test)'

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use uuid::Uuid;

use crate::queue_support::test_db;

/// Insert a run of `pipeline` in `app`'s production; its id.
async fn insert_run(
    db: &DatabaseConnection,
    app: Uuid,
    pipeline: &str,
    kind: &str,
    status: &str,
) -> Result<Uuid, DbErr> {
    let id = Uuid::new_v4();
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO pipeline_runs \
           (id, workspace_id, app_id, environment, pipeline, kind, trigger, status, epochs_at_start) \
         VALUES ($1, $2, $3, 'production', $4, $5, 'manual', $6, '{}'::jsonb)",
        [
            id.into(),
            Uuid::new_v4().into(),
            app.into(),
            pipeline.into(),
            kind.into(),
            status.into(),
        ],
    ))
    .await?;
    Ok(id)
}

async fn set(db: &DatabaseConnection, run: Uuid, assignment: &str) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!("UPDATE pipeline_runs SET {assignment} WHERE id = $1"),
        [run.into()],
    ))
    .await
    .map(drop)
}

/// One incremental and one backfill run may be live per pipeline; a second
/// of either kind is refused while the first is queued or running, and is
/// free again once it ends. Reset and rewind are not live runs of a kind;
/// one of them may be live per pipeline.
#[tokio::test(flavor = "multi_thread")]
async fn one_live_run_per_pipeline_and_kind() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let app = Uuid::new_v4();
    let first = insert_run(&db, app, "github", "incremental", "queued")
        .await
        .expect("the first incremental run");
    for status in ["queued", "running"] {
        assert!(
            insert_run(&db, app, "github", "incremental", status)
                .await
                .is_err(),
            "a second live incremental run ({status}) was written"
        );
    }
    let backfill = insert_run(&db, app, "github", "backfill", "running")
        .await
        .expect("a backfill beside the incremental run");
    assert!(
        insert_run(&db, app, "github", "backfill", "queued")
            .await
            .is_err(),
        "a second live backfill was written"
    );
    // A reset or rewind is beside the live runs, and one at a time per
    // pipeline (`pipeline_runs_one_live_control`).
    let reset = insert_run(&db, app, "github", "reset", "running")
        .await
        .expect("a reset beside the live runs");
    for kind in ["reset", "rewind"] {
        assert!(
            insert_run(&db, app, "github", kind, "queued")
                .await
                .is_err(),
            "a {kind} beside a live reset was written"
        );
    }
    set(&db, reset, "status = 'succeeded'").await.unwrap();
    insert_run(&db, app, "github", "rewind", "queued")
        .await
        .expect("an ended reset frees the pipeline for a rewind");
    insert_run(&db, app, "slack", "incremental", "running")
        .await
        .expect("another pipeline's run");
    insert_run(&db, Uuid::new_v4(), "github", "incremental", "running")
        .await
        .expect("another app's pipeline of the same name");

    set(&db, first, "status = 'succeeded'").await.unwrap();
    set(&db, backfill, "status = 'cancelled'").await.unwrap();
    insert_run(&db, app, "github", "incremental", "queued")
        .await
        .expect("an ended run frees its pipeline");
    insert_run(&db, app, "github", "backfill", "queued")
        .await
        .expect("an ended backfill frees its pipeline");

    assert!(
        insert_run(&db, app, "github", "full", "queued")
            .await
            .is_err(),
        "a kind outside the design's four was written"
    );
}

/// The error line, the column a writer could fill with a quoted record, is
/// at most 300 characters.
#[tokio::test(flavor = "multi_thread")]
async fn the_error_line_is_capped() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let run = insert_run(&db, Uuid::new_v4(), "github", "backfill", "running")
        .await
        .unwrap();
    set(&db, run, &format!("error_text = '{}'", "e".repeat(300)))
        .await
        .expect("300 characters fit");
    assert!(
        set(&db, run, &format!("error_text = '{}'", "e".repeat(301)))
            .await
            .is_err(),
        "301 characters were written"
    );
}

/// A page belongs to its run: one row per `(run, resource, chunk, page_seq)`,
/// none without a run, and all of them gone with it.
#[tokio::test(flavor = "multi_thread")]
async fn pages_are_keyed_by_their_identity_and_go_with_their_run() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let run = insert_run(&db, Uuid::new_v4(), "github", "incremental", "running")
        .await
        .unwrap();
    let page = |run: Uuid, page_seq: i32| {
        Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO pipeline_pages (run_id, resource, page_seq, load_id, status, started_at) \
             VALUES ($1, 'issues', $2, $3, 'loaded', now())",
            [run.into(), page_seq.into(), Uuid::new_v4().into()],
        )
    };
    db.execute_raw(page(run, 1)).await.expect("page 1");
    db.execute_raw(page(run, 2)).await.expect("page 2");
    assert!(
        db.execute_raw(page(run, 1)).await.is_err(),
        "page 1 was written twice"
    );
    assert!(
        db.execute_raw(page(Uuid::new_v4(), 1)).await.is_err(),
        "a page with no run was written"
    );

    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM pipeline_runs WHERE id = $1",
        [run.into()],
    ))
    .await
    .unwrap();
    let left = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT count(*)::bigint AS n FROM pipeline_pages WHERE run_id = $1",
            [run.into()],
        ))
        .await
        .unwrap()
        .expect("a count")
        .try_get::<i64>("", "n")
        .unwrap();
    assert_eq!(left, 0, "the run's pages outlived it");
}

async fn run_seq(db: &DatabaseConnection, run: Uuid) -> i64 {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT run_seq FROM pipeline_runs WHERE id = $1",
            [run.into()],
        ))
        .await
        .expect("read run_seq")
        .expect("the run");
    row.try_get("", "run_seq").expect("run_seq")
}

/// Every run draws a `run_seq` that is above every earlier run's of its
/// pipeline, and it does not go back when the newest run row is deleted
/// (`AddPipelineRunSeq`): a dead run's first page must never take a newer
/// run's `replace` stage.
#[tokio::test(flavor = "multi_thread")]
async fn run_seq_increases_and_never_goes_back() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let app = Uuid::new_v4();
    let first = insert_run(&db, app, "github", "incremental", "succeeded")
        .await
        .unwrap();
    let second = insert_run(&db, app, "github", "incremental", "succeeded")
        .await
        .unwrap();
    let (a, b) = (run_seq(&db, first).await, run_seq(&db, second).await);
    assert!(b > a, "run_seq {b} is not above {a}");
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM pipeline_runs WHERE id = $1",
        [second.into()],
    ))
    .await
    .unwrap();
    let third = insert_run(&db, app, "github", "incremental", "queued")
        .await
        .unwrap();
    let c = run_seq(&db, third).await;
    assert!(
        c > b,
        "run_seq went back to {c} after the newest run ({b}) was deleted"
    );
}
