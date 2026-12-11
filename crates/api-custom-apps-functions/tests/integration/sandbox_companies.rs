//! The registered QuickBooks sandbox companies a provider-sandbox `ctx.fetch`
//! may reach, read through the host port as production wires it
//! (`oxy-server`'s `custom_apps_host_ports()`), against a real database: the
//! realm ids of the workspace's own registered preview sources, and nobody
//! else's.

use entity::{organizations, workspaces};
use sea_orm::{ActiveModelTrait, ActiveValue, ConnectionTrait, DatabaseConnection, Statement};
use uuid::Uuid;

use crate::common::{Schema, fresh_db};

/// One org with its one workspace.
async fn workspace(db: &DatabaseConnection, label: &str) -> Uuid {
    let org = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(org),
        name: ActiveValue::Set(label.into()),
        slug: ActiveValue::Set(format!("{label}-{}", &org.simple().to_string()[..8])),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    let id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: ActiveValue::Set(id),
        org_id: ActiveValue::Set(Some(org)),
        name: ActiveValue::Set(format!("workspace {label}")),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    id
}

/// Register `realm` as `pipeline`'s sandbox in `workspace`.
async fn register(db: &DatabaseConnection, workspace: Uuid, pipeline: &str, realm: &str) {
    let overrides =
        serde_json::json!({ "realm_id": realm, "access_token_var": format!("{pipeline}_TOKEN") });
    db.execute_raw(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO workspace_preview_sources (workspace_id, pipeline_name, environment, overrides) \
         VALUES ($1, $2, 'sandbox', $3)",
        [workspace.into(), pipeline.into(), overrides.into()],
    ))
    .await
    .expect("register sandbox source");
}

#[tokio::test]
async fn reads_the_workspaces_own_registered_realms() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let ours = workspace(&db, "ours").await;
    let theirs = workspace(&db, "theirs").await;
    register(&db, ours, "qb_east", "9130350000000001").await;
    register(&db, ours, "qb_west", "9130350000000002").await;
    register(&db, theirs, "qb_other", "9130350000000003").await;

    let port = crate::host_ports().sandbox_companies;
    let mut realms = port.registered(&db, ours).await.expect("read registry");
    realms.sort();
    assert_eq!(realms, ["9130350000000001", "9130350000000002"]);

    let none = port
        .registered(&db, workspace(&db, "empty").await)
        .await
        .expect("read registry");
    assert!(
        none.is_empty(),
        "a workspace with no sources has no companies"
    );
}
