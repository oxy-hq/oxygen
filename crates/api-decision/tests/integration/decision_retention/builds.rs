//! Decision builds beyond the newest kept: what goes and what an environment pins.

use entity::decision_builds;
use oxy_api_decision::decision::retention;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use uuid::Uuid;

use super::exec;
use crate::common::{Schema, fresh_db};

/// A build `days_ago` old; its row id.
async fn build(db: &DatabaseConnection, ws: Uuid, name: &str, id: &str, days_ago: i32) -> Uuid {
    let row = Uuid::new_v4();
    exec(
        db,
        "INSERT INTO decision_builds \
             (id, workspace_id, decision_name, build_id, module_sha256, file_sha256, created_at) \
         VALUES ($1, $2, $3, $4, 'm', 'f', now() - make_interval(days => $5))",
        vec![
            row.into(),
            ws.into(),
            name.into(),
            id.into(),
            days_ago.into(),
        ],
    )
    .await;
    row
}

async fn point(db: &DatabaseConnection, ws: Uuid, name: &str, env: &str, row: Uuid) {
    exec(
        db,
        "INSERT INTO decision_environments (workspace_id, decision_name, name, build_id) \
         VALUES ($1, $2, $3, $4)",
        vec![ws.into(), name.into(), env.into(), row.into()],
    )
    .await;
}

async fn left(db: &DatabaseConnection, ws: Uuid, name: &str) -> Vec<String> {
    let mut ids: Vec<String> = decision_builds::Entity::find()
        .filter(decision_builds::Column::WorkspaceId.eq(ws))
        .filter(decision_builds::Column::DecisionName.eq(name))
        .all(db)
        .await
        .unwrap()
        .into_iter()
        .map(|b| b.build_id)
        .collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn builds_beyond_the_newest_kept_go_unless_an_environment_serves_one() {
    let (db, _) = fresh_db(Schema::Central).await;
    let ws = Uuid::new_v4();
    let production = build(&db, ws, "pricing", "b1", 50).await;
    build(&db, ws, "pricing", "b2", 40).await;
    build(&db, ws, "pricing", "b3", 30).await;
    build(&db, ws, "pricing", "b4", 20).await;
    let staging = build(&db, ws, "pricing", "b5", 10).await;
    point(&db, ws, "pricing", "production", production).await;
    point(&db, ws, "pricing", "staging", staging).await;
    // Another decision's and another workspace's builds are theirs.
    build(&db, ws, "staffing", "s1", 90).await;
    let other_ws = Uuid::new_v4();
    build(&db, other_ws, "pricing", "o1", 90).await;

    let mut gone = retention::builds::prune(&db, ws, "pricing", 2)
        .await
        .unwrap();
    gone.sort();

    assert_eq!(gone, ["b2", "b3"]);
    assert_eq!(left(&db, ws, "pricing").await, ["b1", "b4", "b5"]);
    assert_eq!(left(&db, ws, "staffing").await, ["s1"]);
    assert_eq!(left(&db, other_ws, "pricing").await, ["o1"]);

    let again = retention::builds::prune(&db, ws, "pricing", 2)
        .await
        .unwrap();
    assert!(again.is_empty());
}
