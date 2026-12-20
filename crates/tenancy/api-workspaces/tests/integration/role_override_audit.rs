//! A workspace role override, and its removal, each leave exactly one audit row.
//!
//! Both writes ran with a `RequestActor` in hand and recorded nothing, so "who
//! made this person a workspace admin" had no answer. The row commits with the
//! change, so these drive the write itself against a real database.
//!
//! Run with:
//! `cargo nextest run -p oxy-api-workspaces --test integration -E 'test(role_override_audit)'`

use entity::workspace_members::WorkspaceRole;
use entity::{audit_events, organizations, users, workspace_members, workspaces};
use oxy_api_workspaces::role_override_writes::{RoleTarget, remove_override, set_override};
use oxy_authz::AuthenticatedUser;
use oxy_surface_core::audit::RequestActor;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde_json::json;
use uuid::Uuid;

use crate::common::test_db;

async fn seed_user(db: &DatabaseConnection, tag: &str) -> users::Model {
    let id = Uuid::new_v4();
    users::ActiveModel {
        id: ActiveValue::Set(id),
        email: ActiveValue::Set(Some(format!("{tag}-{id}@example.com"))),
        name: ActiveValue::Set(tag.into()),
        picture: ActiveValue::Set(None),
        email_verified: ActiveValue::Set(true),
        status: ActiveValue::Set(users::UserStatus::Active),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed user")
}

fn actor_of(u: &users::Model) -> RequestActor {
    RequestActor::session(AuthenticatedUser {
        id: u.id,
        email: u.email.clone(),
        name: u.name.clone(),
        picture: u.picture.clone(),
        status: oxy_authn::user_status_of(&u.status),
        credential: None,
    })
}

/// An org with one workspace and the two people the cases need.
async fn seed(db: &DatabaseConnection) -> (users::Model, RoleTarget) {
    let admin = seed_user(db, "admin").await;
    let member = seed_user(db, "member").await;
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(org_id),
        name: ActiveValue::Set("Override Audit Co".into()),
        slug: ActiveValue::Set(format!("ro-{}", org_id.simple())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    let now = chrono::Utc::now();
    let workspace = workspaces::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        name: ActiveValue::Set("ws".into()),
        org_id: ActiveValue::Set(Some(org_id)),
        status: ActiveValue::Set(workspaces::WorkspaceStatus::Ready),
        created_at: ActiveValue::Set(now.into()),
        updated_at: ActiveValue::Set(now.into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    let target = RoleTarget {
        workspace_id: workspace.id,
        org_id,
        user_id: member.id,
    };
    (admin, target)
}

async fn events(db: &DatabaseConnection, org_id: Uuid) -> Vec<audit_events::Model> {
    audit_events::Entity::find()
        .filter(audit_events::Column::OrgId.eq(org_id))
        .order_by_asc(audit_events::Column::CreatedAt)
        .all(db)
        .await
        .expect("load audit events")
}

#[tokio::test]
async fn setting_an_override_records_before_and_after() {
    let db = test_db().await;
    let (admin, target) = seed(&db).await;

    set_override(&db, &actor_of(&admin), target, WorkspaceRole::Admin)
        .await
        .expect("insert override");
    set_override(&db, &actor_of(&admin), target, WorkspaceRole::Viewer)
        .await
        .expect("update override");

    let rows = events(&db, target.org_id).await;
    assert_eq!(rows.len(), 2, "one row per write: {rows:?}");
    assert!(
        rows.iter()
            .all(|r| r.action == "workspace.member.role_updated")
    );
    assert_eq!(rows[0].workspace_id, Some(target.workspace_id));
    assert_eq!(
        rows[0].target_id.as_deref(),
        Some(target.user_id.to_string().as_str())
    );
    assert!(
        is_null(&rows[0].before),
        "no override before the first write"
    );
    assert_eq!(rows[0].after, Some(json!({ "role": "admin" })));
    assert_eq!(rows[1].before, Some(json!({ "role": "admin" })));
    assert_eq!(rows[1].after, Some(json!({ "role": "viewer" })));
    assert_eq!(rows[1].actor_email, admin.email.clone().unwrap());
}

#[tokio::test]
async fn removing_an_override_records_a_reset_and_removing_none_records_nothing() {
    let db = test_db().await;
    let (admin, target) = seed(&db).await;
    set_override(&db, &actor_of(&admin), target, WorkspaceRole::Admin)
        .await
        .expect("insert override");

    let removed = remove_override(&db, &actor_of(&admin), target)
        .await
        .expect("remove override");
    assert!(removed);
    let again = remove_override(&db, &actor_of(&admin), target)
        .await
        .expect("remove nothing");
    assert!(!again);

    let rows = events(&db, target.org_id).await;
    let resets: Vec<_> = rows
        .iter()
        .filter(|r| r.action == "workspace.member.role_reset")
        .collect();
    assert_eq!(resets.len(), 1, "exactly one reset row: {rows:?}");
    assert_eq!(resets[0].before, Some(json!({ "role": "admin" })));
    assert!(is_null(&resets[0].after));
    let left = workspace_members::Entity::find()
        .filter(workspace_members::Column::WorkspaceId.eq(target.workspace_id))
        .all(&db)
        .await
        .expect("load overrides");
    assert!(left.is_empty());
}

/// A `null` side of a change: stored as SQL NULL or as JSON null, whichever the
/// writer chose; both read "held nothing".
fn is_null(v: &Option<serde_json::Value>) -> bool {
    v.as_ref().is_none_or(serde_json::Value::is_null)
}
