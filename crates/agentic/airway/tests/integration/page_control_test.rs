//! A reset's and a rewind's Postgres side (`agentic_airway::pages::control`;
//! pipelines design §8.1, §5.7): every touched row lands at the epoch the
//! fence raise returned, a reset tombstones, a rewind moves the cursor, and a
//! rewind whose row moved under it writes nothing.
//!
//!   cargo nextest run -p agentic-airway --test integration -E 'test(page_control_test)'

use std::collections::BTreeMap;

use agentic_airway::pages::control::{ControlAction, apply_in, read_rows};
use agentic_airway::pages::key::PipelineRef;
use agentic_airway::pages::state::{ResourceSave, load_resource, save_resource_in, with_cursor};
use airway::Schema;
use airway::state::PipelineState;
use sea_orm::{ConnectionTrait, TransactionTrait};
use serde_json::json;
use uuid::Uuid;

use crate::harness::test_db;

fn pipeline() -> PipelineRef {
    PipelineRef::new(Uuid::new_v4(), "production", "github")
}

async fn save(db: &impl ConnectionTrait, ws: Uuid, p: &PipelineRef, (version, epoch): (i64, i64)) {
    let state = with_cursor(&PipelineState::default(), "issues", json!(7));
    let mut schema = Schema::new("issues");
    schema
        .tables
        .insert("issues".to_string(), airway::schema::Table::new("issues"));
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
            moves_cursor: true,
        },
    )
    .await
    .unwrap();
}

/// A reset tombstones each row at the raised epoch, and gives a resource that
/// never ran a row at that epoch too.
#[tokio::test(flavor = "multi_thread")]
async fn a_reset_tombstones_each_row_at_the_raised_epoch() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, p) = (Uuid::new_v4(), pipeline());
    save(&db, ws, &p, (0, 0)).await;
    let rows = read_rows(&db, ws, &p).await.unwrap();
    assert_eq!(rows["issues"].epoch, 0);
    assert_eq!(rows["issues"].tables, vec!["issues".to_string()]);
    // The fence was already at 4 (an earlier attempt): the raise returned 4.
    let epochs = BTreeMap::from([("issues".to_string(), 4), ("pulls".to_string(), 1)]);
    let txn = db.begin().await.unwrap();
    apply_in(&txn, ws, &p, &ControlAction::Reset, &epochs)
        .await
        .unwrap();
    txn.commit().await.unwrap();
    let issues = load_resource(&db, ws, &p, "issues").await.unwrap();
    assert_eq!((issues.epoch, issues.version), (4, 2));
    assert!(issues.schema.is_none());
    assert_eq!(issues.cursor("issues"), None);
    let pulls = load_resource(&db, ws, &p, "pulls").await.unwrap();
    assert_eq!((pulls.epoch, pulls.version), (1, 0));
    // A page saved before the reset now fails its CAS on the epoch.
    let state = PipelineState::default();
    let stale = save_resource_in(
        &db,
        ws,
        &p,
        "issues",
        ResourceSave {
            state: &state,
            schema: &Schema::new("issues"),
            expected_version: 2,
            epoch: 0,
            moves_cursor: true,
        },
    )
    .await;
    assert!(stale.is_err());
}

/// A rewind sets the cursor, moves the version, `cursor_version` and the
/// epoch, and keeps the schema.
#[tokio::test(flavor = "multi_thread")]
async fn a_rewind_moves_the_cursor_and_the_epoch() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, p) = (Uuid::new_v4(), pipeline());
    save(&db, ws, &p, (0, 0)).await;
    let action = ControlAction::Rewind {
        resources: vec!["issues".to_string()],
        cursor: Some(json!(2)),
    };
    let epochs = BTreeMap::from([("issues".to_string(), 1), ("pulls".to_string(), 1)]);
    apply_in(&db, ws, &p, &action, &epochs).await.unwrap();
    let issues = load_resource(&db, ws, &p, "issues").await.unwrap();
    assert_eq!(issues.cursor("issues"), Some(json!(2)));
    assert_eq!(
        (issues.epoch, issues.version, issues.cursor_version),
        (1, 2, 2)
    );
    assert!(issues.schema.is_some(), "a rewind keeps the tables");
    // A resource that never ran gets a row at the raised epoch.
    let pulls = load_resource(&db, ws, &p, "pulls").await.unwrap();
    assert_eq!((pulls.epoch, pulls.version), (1, 1));
    assert_eq!(pulls.cursor("pulls"), Some(json!(2)));
}

/// A rewind clearing the cursor leaves the resource to start from the
/// source's default; the epoch still moves.
#[tokio::test(flavor = "multi_thread")]
async fn a_rewind_with_no_cursor_clears_it() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, p) = (Uuid::new_v4(), pipeline());
    save(&db, ws, &p, (0, 0)).await;
    let action = ControlAction::Rewind {
        resources: Vec::new(),
        cursor: None,
    };
    let epochs = BTreeMap::from([("issues".to_string(), 1)]);
    apply_in(&db, ws, &p, &action, &epochs).await.unwrap();
    let issues = load_resource(&db, ws, &p, "issues").await.unwrap();
    assert_eq!(issues.cursor("issues"), None);
    assert_eq!(issues.epoch, 1);
}

/// The legacy reset moves the epoch with the version.
#[tokio::test(flavor = "multi_thread")]
async fn clear_pipeline_state_moves_the_epoch() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (ws, p) = (Uuid::new_v4(), pipeline());
    save(&db, ws, &p, (0, 0)).await;
    let name = p.resource_state_name("issues");
    agentic_airway::reset::clear_pipeline_state(&db, ws, &name)
        .await
        .unwrap();
    agentic_airway::reset::clear_pipeline_state(&db, ws, &name)
        .await
        .unwrap();
    let row = load_resource(&db, ws, &p, "issues").await.unwrap();
    assert_eq!((row.epoch, row.version), (2, 3));
    assert!(row.schema.is_none());
}
