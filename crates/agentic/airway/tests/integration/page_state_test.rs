//! A manifest pipeline's per-resource state rows (`agentic_airway::pages::state`;
//! pipelines design §5.5, §5.2 step 7): the CAS on version and epoch, the
//! `cursor_version` step, and a transaction that rolls the save back.
//!
//!   cargo nextest run -p agentic-airway --test integration -E 'test(page_state_test)'

use agentic_airway::pages::key::PipelineRef;
use agentic_airway::pages::state::{
    ResourceSave, SaveError, epochs, load_resource, save_resource_in, with_cursor,
};
use airway::Schema;
use airway::state::PipelineState;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait};
use serde_json::json;
use uuid::Uuid;

use crate::harness::test_db;

fn pipeline() -> PipelineRef {
    PipelineRef::new(Uuid::new_v4(), "production", "github")
}

async fn save(
    db: &impl ConnectionTrait,
    ws: Uuid,
    p: &PipelineRef,
    cursor: i64,
    (version, epoch, moves): (i64, i64, bool),
) -> Result<(), SaveError> {
    let state = with_cursor(&PipelineState::default(), "issues", json!(cursor));
    let schema = Schema::new("issues");
    save_resource_in(
        db,
        ws,
        p,
        "issues",
        ResourceSave {
            state: &state,
            schema: &schema,
            expected_version: version,
            epoch,
            moves_cursor: moves,
        },
    )
    .await
}

async fn set_epoch(db: &DatabaseConnection, ws: Uuid, p: &PipelineRef, epoch: i64) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE airway_workspace_pipeline_state SET epoch = $3, version = version + 1 \
          WHERE workspace_id = $1 AND pipeline_name = $2",
        [
            ws.into(),
            p.resource_state_name("issues").into(),
            epoch.into(),
        ],
    ))
    .await
    .unwrap();
}

/// The first save inserts at version 1; each incremental save moves the
/// version and `cursor_version` by one, a schema-only save the version alone.
#[tokio::test(flavor = "multi_thread")]
async fn saves_move_version_and_cursor_version() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, p) = (Uuid::new_v4(), pipeline());
    save(&db, ws, &p, 1, (0, 0, true)).await.unwrap();
    let row = load_resource(&db, ws, &p, "issues").await.unwrap();
    assert_eq!((row.version, row.cursor_version, row.epoch), (1, 1, 0));
    assert_eq!(row.cursor("issues"), Some(json!(1)));
    save(&db, ws, &p, 2, (1, 0, true)).await.unwrap();
    save(&db, ws, &p, 2, (2, 0, false)).await.unwrap();
    let row = load_resource(&db, ws, &p, "issues").await.unwrap();
    assert_eq!((row.version, row.cursor_version), (3, 2));
}

/// A save from a version the row has left writes nothing, and says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_stale_version_conflicts() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, p) = (Uuid::new_v4(), pipeline());
    save(&db, ws, &p, 1, (0, 0, true)).await.unwrap();
    save(&db, ws, &p, 2, (1, 0, true)).await.unwrap();
    let err = save(&db, ws, &p, 9, (1, 0, true)).await.unwrap_err();
    assert!(matches!(err, SaveError::Conflict { .. }), "{err}");
    // Two first claims of a resource with no row: the second insert conflicts.
    let err = save(&db, ws, &p, 9, (0, 0, true)).await.unwrap_err();
    assert!(matches!(err, SaveError::Conflict { .. }), "{err}");
    let row = load_resource(&db, ws, &p, "issues").await.unwrap();
    assert_eq!(row.cursor("issues"), Some(json!(2)));
}

/// A reset raised the epoch: a page of the old epoch writes nothing even at
/// the version it read (§5.7: the epoch in step 7's CAS).
#[tokio::test(flavor = "multi_thread")]
async fn a_raised_epoch_conflicts_at_the_same_version() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, p) = (Uuid::new_v4(), pipeline());
    save(&db, ws, &p, 1, (0, 0, true)).await.unwrap();
    set_epoch(&db, ws, &p, 1).await;
    // Version 2 now, epoch 1: the old epoch's claim at version 2 conflicts.
    let err = save(&db, ws, &p, 5, (2, 0, true)).await.unwrap_err();
    assert!(matches!(err, SaveError::Conflict { .. }), "{err}");
    save(&db, ws, &p, 5, (2, 1, true)).await.unwrap();
}

/// The save joins the caller's transaction: a rollback leaves the row as it
/// was.
#[tokio::test(flavor = "multi_thread")]
async fn a_rolled_back_transaction_saves_nothing() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, p) = (Uuid::new_v4(), pipeline());
    save(&db, ws, &p, 1, (0, 0, true)).await.unwrap();
    let txn = db.begin().await.unwrap();
    save(&txn, ws, &p, 2, (1, 0, true)).await.unwrap();
    txn.rollback().await.unwrap();
    let row = load_resource(&db, ws, &p, "issues").await.unwrap();
    assert_eq!((row.version, row.cursor("issues")), (1, Some(json!(1))));
}

/// `epochs` reads every resource's epoch, 0 for one with no row, and only
/// this pipeline's rows.
#[tokio::test(flavor = "multi_thread")]
async fn epochs_reads_each_resource_and_defaults_to_zero() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, p) = (Uuid::new_v4(), pipeline());
    save(&db, ws, &p, 1, (0, 0, true)).await.unwrap();
    set_epoch(&db, ws, &p, 3).await;
    let other = PipelineRef::new(p.app_id, "production", "github_2");
    save(&db, ws, &other, 1, (0, 0, true)).await.unwrap();
    let got = epochs(&db, ws, &p, &["comments", "issues"]).await.unwrap();
    assert_eq!(got["issues"], 3);
    assert_eq!(got["comments"], 0);
    assert_eq!(got.len(), 2);
}

/// The status read (`pages::status`): each resource's counters and tables,
/// and its cursor only as a size; another pipeline's rows are not read.
#[tokio::test(flavor = "multi_thread")]
async fn page_state_test_the_status_read_sizes_a_cursor_and_names_tables() {
    use agentic_airway::pages::status::resource_summaries;

    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, p) = (Uuid::new_v4(), pipeline());
    assert!(resource_summaries(&db, ws, &p).await.unwrap().is_empty());
    save(&db, ws, &p, 12345, (0, 0, true)).await.unwrap();
    let other = PipelineRef::new(p.app_id, "production", "githubs");
    save(&db, ws, &other, 1, (0, 0, true)).await.unwrap();

    let mut schema = Schema::new("issues");
    schema.ensure_table("issues__labels");
    schema.ensure_table("issues");
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE airway_workspace_pipeline_state SET schema_json = $3 \
          WHERE workspace_id = $1 AND pipeline_name = $2",
        [
            ws.into(),
            p.resource_state_name("issues").into(),
            serde_json::to_value(&schema).unwrap().into(),
        ],
    ))
    .await
    .unwrap();

    let rows = resource_summaries(&db, ws, &p).await.unwrap();
    let names: Vec<&str> = rows.keys().map(String::as_str).collect();
    assert_eq!(names, ["issues"], "only this pipeline's rows");
    let issues = &rows["issues"];
    assert_eq!(issues.cursor_bytes, Some("12345".len() as u64));
    assert_eq!(
        (issues.version, issues.epoch, issues.cursor_version),
        (1, 0, 1)
    );
    assert_eq!(issues.tables, ["issues", "issues__labels"], "in name order");
}
