//! The operating graph's database fixture: an org with two stores, a
//! location-scoped and an org-wide role, an app, and helpers for people and
//! places. Shared by this group's `operating_graph` tests and, by path, by
//! `oxy-server`'s `operating_graph_surfaces`, which holds the cases that need a
//! second surface crate (`internal-docs/domain-boundaries.md` S3: a test that
//! needs two surfaces is the composition root's).

// Each binary uses only some of the helpers.
#![allow(dead_code)]

use entity::{
    apps, locations, org_frontline_members, org_members, org_roles, organizations, users,
};
use oxy_surface_core::operating_graph::dto::AssignmentSpec;
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use uuid::Uuid;

pub(crate) struct Fx {
    pub(crate) org: Uuid,
    pub(crate) other_org: Uuid,
    pub(crate) app: Uuid,
    pub(crate) store: Uuid,
    pub(crate) other_store: Uuid,
    pub(crate) shift_lead: Uuid,
    pub(crate) area_manager: Uuid,
}

pub(crate) async fn org(db: &DatabaseConnection) -> Uuid {
    let id = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(id),
        name: ActiveValue::Set("Poke".into()),
        slug: ActiveValue::Set(format!("poke-{}", &id.simple().to_string()[..8])),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    id
}

pub(crate) async fn user(db: &DatabaseConnection, name: &str, email: Option<String>) -> Uuid {
    let id = Uuid::new_v4();
    users::ActiveModel {
        id: ActiveValue::Set(id),
        email: ActiveValue::Set(email),
        name: ActiveValue::Set(name.into()),
        picture: ActiveValue::Set(None),
        email_verified: ActiveValue::Set(false),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed user");
    id
}

pub(crate) async fn member(db: &DatabaseConnection, org: Uuid, name: &str) -> Uuid {
    let id = user(
        db,
        name,
        Some(format!("{}@example.com", Uuid::new_v4().simple())),
    )
    .await;
    org_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_id: ActiveValue::Set(org),
        user_id: ActiveValue::Set(id),
        role: ActiveValue::Set(entity::org_members::OrgRole::Member),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed membership");
    id
}

pub(crate) async fn worker(db: &DatabaseConnection, org: Uuid, name: &str, status: &str) -> Uuid {
    let id = user(db, name, None).await;
    org_frontline_members::ActiveModel {
        org_id: ActiveValue::Set(org),
        user_id: ActiveValue::Set(id),
        status: ActiveValue::Set(status.into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("enrol worker");
    id
}

pub(crate) async fn location(db: &DatabaseConnection, org: Uuid, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    let now = chrono::Utc::now().fixed_offset();
    locations::ActiveModel {
        id: ActiveValue::Set(id),
        org_id: ActiveValue::Set(org),
        name: ActiveValue::Set(name.into()),
        status: ActiveValue::Set("open".into()),
        timezone: ActiveValue::Set("UTC".into()),
        external_id: ActiveValue::Set(None),
        parent_id: ActiveValue::Set(None),
        kind: ActiveValue::Set(Some("store".into())),
        created_at: ActiveValue::Set(now),
        updated_at: ActiveValue::Set(now),
    }
    .insert(db)
    .await
    .expect("seed location");
    id
}

pub(crate) async fn role(db: &DatabaseConnection, org: Uuid, name: &str, scope: &str) -> Uuid {
    let id = Uuid::new_v4();
    let now = chrono::Utc::now().fixed_offset();
    org_roles::ActiveModel {
        id: ActiveValue::Set(id),
        org_id: ActiveValue::Set(org),
        name: ActiveValue::Set(name.into()),
        scope: ActiveValue::Set(scope.into()),
        created_at: ActiveValue::Set(now),
        updated_at: ActiveValue::Set(now),
    }
    .insert(db)
    .await
    .expect("seed role");
    id
}

pub(crate) async fn seed(db: &DatabaseConnection) -> Fx {
    let org_id = org(db).await;
    let other_org = org(db).await;
    let workspace = Uuid::new_v4();
    entity::workspaces::ActiveModel {
        id: ActiveValue::Set(workspace),
        org_id: ActiveValue::Set(Some(org_id)),
        name: ActiveValue::Set("workspace".into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    let app = Uuid::new_v4();
    apps::ActiveModel {
        id: ActiveValue::Set(app),
        org_id: ActiveValue::Set(org_id),
        project_id: ActiveValue::Set(workspace),
        slug: ActiveValue::Set("store-ops".into()),
        name: ActiveValue::Set("Store Ops".into()),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("git@example.com:poke/app.git".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set("git".into()),
        source_config: ActiveValue::Set(serde_json::json!({})),
        visibility: ActiveValue::Set("org".into()),
        published_at: ActiveValue::Set(Some(chrono::Utc::now().fixed_offset())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app");
    Fx {
        org: org_id,
        other_org,
        app,
        store: location(db, org_id, "Clovis").await,
        other_store: location(db, other_org, "Elsewhere").await,
        shift_lead: role(db, org_id, "Shift Lead", "location").await,
        area_manager: role(db, org_id, "Area Manager", "franchisor").await,
    }
}

pub(crate) fn at(role_id: Uuid, location_id: Option<Uuid>) -> AssignmentSpec {
    AssignmentSpec {
        role_id,
        location_id,
        supervisor_id: None,
    }
}
