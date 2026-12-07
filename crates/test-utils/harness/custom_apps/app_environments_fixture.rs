//! The seeding and pointer helpers the app-environment tests share: a fresh
//! org, workspace and app, a build, an environment pointed at a build with no
//! history, and what the fixed environments serve. Out of
//! `oxy-api-custom-apps`' `tests/integration/app_environments.rs` in
//! custom-apps split C10b, so the publish piece's group
//! (`oxy-api-custom-apps-publish`) includes the same helpers: that group
//! `#[path]`-includes this file as `app_environments`, and the surface's
//! `app_environments` re-exports it, so both name them
//! `crate::app_environments::…`.

#![allow(dead_code)]

use entity::{app_builds, apps, organizations, users, workspaces};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement,
};
use uuid::Uuid;

pub(crate) async fn seed_user(conn: &DatabaseConnection) -> Uuid {
    let id = Uuid::new_v4();
    users::ActiveModel {
        id: ActiveValue::Set(id),
        email: ActiveValue::Set(Some(format!("env-{id}@example.com"))),
        name: ActiveValue::Set("Environments Test".into()),
        picture: ActiveValue::Set(None),
        email_verified: ActiveValue::Set(true),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed user");
    id
}

/// A fresh org, workspace and app with no build pointers.
pub(crate) async fn seed_app(conn: &DatabaseConnection) -> Uuid {
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(org_id),
        name: ActiveValue::Set("Env Org".into()),
        slug: ActiveValue::Set(format!("env-org-{}", org_id.simple())),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed org");

    let workspace_id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: ActiveValue::Set(workspace_id),
        name: ActiveValue::Set("Env Workspace".into()),
        org_id: ActiveValue::Set(Some(org_id)),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed workspace");

    let app_id = Uuid::new_v4();
    apps::ActiveModel {
        id: ActiveValue::Set(app_id),
        slug: ActiveValue::Set(format!("env-app-{}", app_id.simple())),
        name: ActiveValue::Set("Env App".into()),
        org_id: ActiveValue::Set(org_id),
        project_id: ActiveValue::Set(workspace_id),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("env/test".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set("s3".into()),
        source_config: ActiveValue::Set(serde_json::json!({})),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed app");
    app_id
}

pub(crate) async fn seed_build(conn: &DatabaseConnection, app_id: Uuid, label: &str) -> Uuid {
    let id = Uuid::new_v4();
    app_builds::ActiveModel {
        id: ActiveValue::Set(id),
        app_id: ActiveValue::Set(app_id),
        build_id: ActiveValue::Set(format!("{label}-{}", id.simple())),
        s3_prefix: ActiveValue::Set(format!("customer-apps/{app_id}/builds/{label}/")),
        created_at: ActiveValue::Set(chrono::Utc::now().into()),
        validation_status: ActiveValue::Set("passed".into()),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed build");
    id
}

/// Point staging (`draft`) and production (`published`) at builds directly,
/// with no history: the rows, as a pointer written outside the publish path
/// would leave them. `None` clears an environment that has a row.
pub(crate) async fn point(
    conn: &DatabaseConnection,
    app_id: Uuid,
    draft: Option<Uuid>,
    published: Option<Uuid>,
) {
    set_pointer(conn, app_id, &AppEnvironment::Staging, draft).await;
    set_pointer(conn, app_id, &AppEnvironment::Production, published).await;
}

/// Point one fixed environment at a build directly, with no history. `None`
/// clears it if it has a row.
pub(crate) async fn set_pointer<C: ConnectionTrait>(
    conn: &C,
    app_id: Uuid,
    environment: &AppEnvironment,
    build: Option<Uuid>,
) {
    let statement = match build {
        Some(_) => {
            "INSERT INTO app_environments (app_id, name, kind, build_id) \
             VALUES ($1, $2, $2, $3) \
             ON CONFLICT (app_id, name) DO UPDATE SET build_id = EXCLUDED.build_id"
        }
        None => "UPDATE app_environments SET build_id = $3 WHERE app_id = $1 AND name = $2",
    };
    conn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        statement,
        [app_id.into(), environment.name().into(), build.into()],
    ))
    .await
    .expect("point app");
}

/// The builds production and staging serve, from their environment rows —
/// what `apps.published_build_id` / `apps.draft_build_id` used to say.
pub(crate) async fn serving<C: ConnectionTrait>(
    conn: &C,
    app_id: Uuid,
) -> oxy_custom_apps::environments::FixedPointers {
    oxy_custom_apps::environments::fixed_pointers(conn, app_id)
        .await
        .expect("read the environments")
}
