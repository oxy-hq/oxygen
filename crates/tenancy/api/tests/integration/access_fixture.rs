//! Rows for the access-control cases: people, an org, its members, teams, an
//! app and the grants on it. Plain inserts, so a case states the world it
//! needs in a few lines and nothing here runs product code.

use chrono::Utc;
use entity::org_members::OrgRole;
use entity::{
    app_members, app_team_grants, apps, org_frontline_members, org_members, org_team_members,
    org_teams, organizations, users, workspaces,
};
use oxy_authz::AuthenticatedUser;
use oxy_surface_core::audit::RequestActor;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, DatabaseConnection};
use uuid::Uuid;

pub async fn seed_user(db: &DatabaseConnection, tag: &str) -> users::Model {
    let id = Uuid::new_v4();
    users::ActiveModel {
        id: Set(id),
        email: Set(Some(format!("{tag}-{id}@access.test"))),
        name: Set(format!("{tag} person")),
        picture: Set(None),
        email_verified: Set(true),
        status: Set(users::UserStatus::Active),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed user")
}

pub fn actor_of(u: &users::Model) -> RequestActor {
    RequestActor::session(AuthenticatedUser {
        id: u.id,
        email: u.email.clone(),
        name: u.name.clone(),
        picture: u.picture.clone(),
        status: oxy_authn::user_status_of(&u.status),
        credential: None,
    })
}

pub async fn seed_org(db: &DatabaseConnection) -> organizations::Model {
    let id = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(id),
        name: Set(format!("Access Org {id}")),
        slug: Set(format!("access-{}", id.simple())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org")
}

pub async fn seed_workspace(db: &DatabaseConnection, org_id: Uuid) -> Uuid {
    let now = Utc::now();
    let id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: Set(id),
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
    id
}

pub async fn join(
    db: &DatabaseConnection,
    org_id: Uuid,
    user_id: Uuid,
    role: OrgRole,
) -> org_members::Model {
    org_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        org_id: Set(org_id),
        user_id: Set(user_id),
        role: Set(role),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed membership")
}

pub async fn seed_app(
    db: &DatabaseConnection,
    org_id: Uuid,
    workspace_id: Uuid,
    visibility: &str,
) -> apps::Model {
    let id = Uuid::new_v4();
    apps::ActiveModel {
        id: Set(id),
        org_id: Set(org_id),
        project_id: Set(workspace_id),
        slug: Set(format!("app-{}", id.simple())),
        name: Set("Access App".into()),
        branch: Set("main".into()),
        source_repo: Set("git@example.com:acme/app.git".into()),
        status: Set("active".into()),
        source_type: Set("s3".into()),
        source_config: Set(serde_json::json!({})),
        visibility: Set(visibility.into()),
        published_at: Set(Some(Utc::now().fixed_offset())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app")
}

pub async fn seed_team(db: &DatabaseConnection, org_id: Uuid, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    org_teams::ActiveModel {
        id: Set(id),
        org_id: Set(org_id),
        name: Set(name.into()),
        description: Set(None),
        created_at: Set(Utc::now().into()),
        updated_at: Set(Utc::now().into()),
        created_by: Set(None),
    }
    .insert(db)
    .await
    .expect("seed team");
    id
}

pub async fn team_member(db: &DatabaseConnection, team_id: Uuid, user_id: Uuid) {
    org_team_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        team_id: Set(team_id),
        user_id: Set(user_id),
        created_at: Set(Utc::now().into()),
        created_by: Set(None),
    }
    .insert(db)
    .await
    .expect("seed team member");
}

pub async fn grant_user(db: &DatabaseConnection, app_id: Uuid, user_id: Uuid, role: &str) {
    app_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        app_id: Set(app_id),
        user_id: Set(user_id),
        role: Set(role.into()),
        created_at: Set(Utc::now().into()),
        created_by: Set(None),
    }
    .insert(db)
    .await
    .expect("seed app grant");
}

pub async fn grant_team(db: &DatabaseConnection, app_id: Uuid, team_id: Uuid, role: &str) {
    app_team_grants::ActiveModel {
        id: Set(Uuid::new_v4()),
        app_id: Set(app_id),
        team_id: Set(team_id),
        role: Set(role.into()),
        created_at: Set(Utc::now().into()),
        created_by: Set(None),
    }
    .insert(db)
    .await
    .expect("seed team grant");
}

/// An active frontline worker of `org_id`: no `org_members` row.
pub async fn enroll_frontline(db: &DatabaseConnection, org_id: Uuid, user_id: Uuid) {
    org_frontline_members::ActiveModel {
        org_id: Set(org_id),
        user_id: Set(user_id),
        status: Set(org_frontline_members::STATUS_ACTIVE.into()),
        created_at: Set(Utc::now().into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed frontline worker");
}
