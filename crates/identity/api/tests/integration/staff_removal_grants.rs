//! Staff removal of an org member ends their team rows and app grants in that
//! org, as the org's own removal does: inviting them back must not restore any
//! of it. A frontline worker's grant in the same org is not theirs to end.
//!
//! Own database per case (the shared harness), unlike `admin_membership_audit`,
//! which uses the shared one and skips where none is set.
//!
//! Run with:
//! `cargo nextest run -p oxy-api-identity --test integration -E 'test(staff_removal_grants)'`

use axum::extract::Path;
use chrono::Utc;
use entity::org_members::OrgRole;
use entity::{
    app_members, apps, org_frontline_members, org_members, org_team_members, org_teams,
    organizations, users, workspaces,
};
use oxy_access::staff::admin_scope::AdminScope;
use oxy_api_identity::admin::users_admin::remove_from_org;
use oxy_authz::AuthenticatedUser;
use oxy_surface_core::audit::RequestActor;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    Set,
};
use uuid::Uuid;

use crate::common::test_db;

async fn user(db: &DatabaseConnection, tag: &str) -> users::Model {
    let id = Uuid::new_v4();
    users::ActiveModel {
        id: Set(id),
        email: Set(Some(format!("{tag}-{id}@removal.test"))),
        name: Set(tag.into()),
        picture: Set(None),
        email_verified: Set(true),
        status: Set(users::UserStatus::Active),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed user")
}

async fn member(db: &DatabaseConnection, org_id: Uuid, user_id: Uuid, role: OrgRole) {
    org_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        org_id: Set(org_id),
        user_id: Set(user_id),
        role: Set(role),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed membership");
}

async fn grant(db: &DatabaseConnection, app_id: Uuid, user_id: Uuid) {
    app_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        app_id: Set(app_id),
        user_id: Set(user_id),
        role: Set("member".into()),
        created_at: Set(Utc::now().into()),
        created_by: Set(None),
    }
    .insert(db)
    .await
    .expect("seed grant");
}

async fn seed_org(db: &DatabaseConnection) -> Uuid {
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org_id),
        name: Set("Removal Co".into()),
        slug: Set(format!("rm-{}", org_id.simple())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    org_id
}

async fn seed_crew(db: &DatabaseConnection, org_id: Uuid, user_id: Uuid) {
    org_frontline_members::ActiveModel {
        org_id: Set(org_id),
        user_id: Set(user_id),
        status: Set(org_frontline_members::STATUS_ACTIVE.into()),
        created_at: Set(Utc::now().into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed crew");
}

/// A restricted app in a new workspace of the org.
async fn seed_restricted_app(db: &DatabaseConnection, org_id: Uuid) -> Uuid {
    let now = Utc::now();
    let ws = Uuid::new_v4();
    workspaces::ActiveModel {
        id: Set(ws),
        name: Set("ws".into()),
        org_id: Set(Some(org_id)),
        status: Set(workspaces::WorkspaceStatus::Ready),
        created_at: Set(now.into()),
        updated_at: Set(now.into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    let app_id = Uuid::new_v4();
    apps::ActiveModel {
        id: Set(app_id),
        org_id: Set(org_id),
        project_id: Set(ws),
        slug: Set(format!("a-{}", app_id.simple())),
        name: Set("App".into()),
        branch: Set("main".into()),
        source_repo: Set("x/y".into()),
        status: Set("active".into()),
        source_type: Set("s3".into()),
        source_config: Set(serde_json::json!({})),
        visibility: Set("members".into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app");
    app_id
}

async fn seed_team_row(db: &DatabaseConnection, org_id: Uuid, user_id: Uuid) {
    let now = Utc::now();
    let team = Uuid::new_v4();
    org_teams::ActiveModel {
        id: Set(team),
        org_id: Set(org_id),
        name: Set("Finance".into()),
        description: Set(None),
        created_at: Set(now.into()),
        updated_at: Set(now.into()),
        created_by: Set(None),
    }
    .insert(db)
    .await
    .expect("seed team");
    org_team_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        team_id: Set(team),
        user_id: Set(user_id),
        created_at: Set(now.into()),
        created_by: Set(None),
    }
    .insert(db)
    .await
    .expect("seed team row");
}

fn staff_actor(staff: &users::Model) -> RequestActor {
    RequestActor::session(AuthenticatedUser {
        id: staff.id,
        email: staff.email.clone(),
        name: staff.name.clone(),
        picture: None,
        status: oxy_authn::user_status_of(&staff.status),
        credential: None,
    })
}

async fn grants_of(db: &DatabaseConnection, user_id: Uuid) -> u64 {
    app_members::Entity::find()
        .filter(app_members::Column::UserId.eq(user_id))
        .count(db)
        .await
        .expect("count grants")
}

async fn team_rows_of(db: &DatabaseConnection, user_id: Uuid) -> u64 {
    org_team_members::Entity::find()
        .filter(org_team_members::Column::UserId.eq(user_id))
        .count(db)
        .await
        .expect("count team rows")
}

#[tokio::test]
async fn staff_removal_ends_the_members_team_rows_and_app_grants() {
    let db = test_db().await;
    let staff = user(&db, "staff").await;
    let leaver = user(&db, "leaver").await;
    let owner = user(&db, "owner").await;
    let crew = user(&db, "crew").await;
    let org_id = seed_org(&db).await;
    member(&db, org_id, owner.id, OrgRole::Owner).await;
    member(&db, org_id, leaver.id, OrgRole::Member).await;
    seed_crew(&db, org_id, crew.id).await;
    let app_id = seed_restricted_app(&db, org_id).await;
    grant(&db, app_id, leaver.id).await;
    grant(&db, app_id, crew.id).await;
    seed_team_row(&db, org_id, leaver.id).await;

    remove_from_org(
        staff_actor(&staff),
        AdminScope::unbounded(),
        Path((leaver.id, org_id)),
    )
    .await
    .expect("remove_from_org");
    // Re-added, as an invitation would.
    member(&db, org_id, leaver.id, OrgRole::Member).await;

    let own = (
        grants_of(&db, leaver.id).await,
        team_rows_of(&db, leaver.id).await,
    );
    assert_eq!(own, (0, 0), "nothing old comes back");
    assert_eq!(
        grants_of(&db, crew.id).await,
        1,
        "a frontline worker's grant is untouched"
    );
}
