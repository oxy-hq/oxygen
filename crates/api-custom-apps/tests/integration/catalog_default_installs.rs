//! Built-in apps (`internal-docs/catalog-apps.md` §2.6): an install Oxy makes
//! in an org (`catalog_installs::ensure_install`), and the sweep that keeps a
//! default app in every org.
//!
//! The seeded app declares no OLTP files, so its installs are `ready` without a
//! store; the store's own cases are in `catalog_install_store`.

use entity::apps;
use oxy_api_custom_apps::catalog_installs::sweep::sweep_once;
use oxy_api_custom_apps::catalog_installs::{Ensured, ensure_install};
use oxy_custom_apps::catalog::install_state::{StoreState, state_of};
use oxy_server::dev::seed::fixture as seed;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use uuid::Uuid;

use super::catalog_installs::{
    install, list, seed_app, seed_global_owner, seed_org, seed_workspace, seeded_app,
};
use crate::common::{examples_path, test_db};

/// The seeded app, listed, and the database.
async fn catalog() -> (DatabaseConnection, apps::Model) {
    let db = test_db().await;
    seed::seed_demo(Some(examples_path())).await.expect("seed");
    let staff = seed_global_owner(&db).await;
    let app = seeded_app(&db).await;
    list(&staff, app.id).await.expect("list");
    (db, app)
}

async fn installs_in(db: &DatabaseConnection, org_id: Uuid) -> Vec<apps::Model> {
    apps::Entity::find()
        .filter(apps::Column::OrgId.eq(org_id))
        .filter(apps::Column::SourceType.eq("catalog"))
        .all(db)
        .await
        .expect("installs")
}

#[tokio::test]
async fn ensure_installs_once_published_in_the_orgs_workspace() {
    let (db, app) = catalog().await;
    let org = seed_org(&db, "built-in").await;
    let workspace = seed_workspace(&db, org.id).await;
    let Ensured::Created(row) = ensure_install((&db, crate::oltp()), &app, org.id)
        .await
        .expect("ensure")
    else {
        panic!("the first ensure creates the install");
    };
    assert_eq!(row.slug, app.slug);
    assert_eq!(row.project_id, workspace);
    assert!(
        row.published_at.is_some(),
        "an install is published at once"
    );
    let state = state_of(&db, row.id)
        .await
        .expect("state")
        .expect("a state row");
    assert_eq!(StoreState::parse(&state.store), Some(StoreState::Ready));
    assert_eq!(
        ensure_install((&db, crate::oltp()), &app, org.id)
            .await
            .expect("ensure again"),
        Ensured::Existing(row)
    );
    assert_eq!(installs_in(&db, org.id).await.len(), 1);
}

#[tokio::test]
async fn ensure_takes_the_app_suffix_when_the_slug_is_taken() {
    let (db, app) = catalog().await;
    let org = seed_org(&db, "taken").await;
    let workspace = seed_workspace(&db, org.id).await;
    seed_app(&db, org.id, workspace, &app.slug, "s3").await;
    let Ensured::Created(row) = ensure_install((&db, crate::oltp()), &app, org.id)
        .await
        .expect("ensure")
    else {
        panic!("a free suffix installs");
    };
    assert_eq!(row.slug, format!("{}-app", app.slug));

    let crowded = seed_org(&db, "crowded").await;
    let workspace = seed_workspace(&db, crowded.id).await;
    seed_app(&db, crowded.id, workspace, &app.slug, "s3").await;
    seed_app(
        &db,
        crowded.id,
        workspace,
        &format!("{}-app", app.slug),
        "s3",
    )
    .await;
    assert_eq!(
        ensure_install((&db, crate::oltp()), &app, crowded.id)
            .await
            .expect("ensure"),
        Ensured::SlugTaken
    );
    assert!(installs_in(&db, crowded.id).await.is_empty());
}

#[tokio::test]
async fn ensure_finds_a_hand_made_install_under_another_slug() {
    let (db, app) = catalog().await;
    let staff = seed_global_owner(&db).await;
    let org = seed_org(&db, "by-hand").await;
    let workspace = seed_workspace(&db, org.id).await;
    let by_hand = install(&staff, app.id, org.id, workspace, "our-copy")
        .await
        .expect("install by hand");
    let Ensured::Existing(row) = ensure_install((&db, crate::oltp()), &app, org.id)
        .await
        .expect("ensure")
    else {
        panic!("the hand-made install counts");
    };
    assert_eq!(row.id, by_hand);
    assert_eq!(installs_in(&db, org.id).await.len(), 1);
}

#[tokio::test]
async fn a_lost_race_reads_as_existing() {
    let (db, app) = catalog().await;
    let org = seed_org(&db, "race").await;
    seed_workspace(&db, org.id).await;
    let (a, b) = tokio::join!(
        ensure_install((&db, crate::oltp()), &app, org.id),
        ensure_install((&db, crate::oltp()), &app, org.id)
    );
    let outcomes = [a.expect("first"), b.expect("second")];
    let created = outcomes
        .iter()
        .filter(|o| matches!(o, Ensured::Created(_)))
        .count();
    assert_eq!(created, 1, "{outcomes:?}");
    assert!(
        outcomes
            .iter()
            .all(|o| matches!(o, Ensured::Created(_) | Ensured::Existing(_))),
        "{outcomes:?}"
    );
    assert_eq!(installs_in(&db, org.id).await.len(), 1);
}

#[tokio::test]
async fn an_org_without_a_workspace_is_skipped() {
    let (db, app) = catalog().await;
    let org = seed_org(&db, "empty").await;
    assert_eq!(
        ensure_install((&db, crate::oltp()), &app, org.id)
            .await
            .expect("ensure"),
        Ensured::NoWorkspace
    );
}

// ── The sweep ────────────────────────────────────────────────────────────────

async fn set_default(db: &DatabaseConnection, app_id: Uuid, on: bool) {
    use sea_orm::{ActiveModelTrait, ActiveValue};
    entity::catalog_apps::ActiveModel {
        app_id: ActiveValue::Unchanged(app_id),
        is_default: ActiveValue::Set(on),
        ..Default::default()
    }
    .update(db)
    .await
    .expect("set the default flag");
}

#[tokio::test]
async fn sweep_installs_default_apps_into_every_org_with_a_workspace_and_not_others() {
    let (db, app) = catalog().await;
    let staff = seed_global_owner(&db).await;
    set_default(&db, app.id, true).await;
    // A second listed app that is not a default.
    let publisher = seed_org(&db, "other-publisher").await;
    let publisher_ws = seed_workspace(&db, publisher.id).await;
    let other = seed_app(&db, publisher.id, publisher_ws, "other", "s3").await;
    list(&staff, other.id).await.expect("list the other app");

    let first = seed_org(&db, "first").await;
    seed_workspace(&db, first.id).await;
    let second = seed_org(&db, "second").await;
    seed_workspace(&db, second.id).await;
    let bare = seed_org(&db, "bare").await;

    let report = sweep_once(&db, crate::oltp()).await.expect("sweep");
    assert!(report.installed >= 2, "{report:?}");
    for org in [&first, &second] {
        let installs = installs_in(&db, org.id).await;
        assert_eq!(installs.len(), 1, "{}", org.slug);
        assert_eq!(
            installs[0].source_config["catalog_app_id"],
            serde_json::json!(app.id),
            "only the default app"
        );
    }
    assert!(installs_in(&db, bare.id).await.is_empty());
    assert!(
        installs_in(&db, app.org_id)
            .await
            .iter()
            .all(|i| i.source_config["catalog_app_id"] != serde_json::json!(app.id)),
        "the publisher's own org holds the app itself"
    );
}

#[tokio::test]
async fn turning_default_off_keeps_existing_installs() {
    let (db, app) = catalog().await;
    set_default(&db, app.id, true).await;
    let org = seed_org(&db, "kept").await;
    seed_workspace(&db, org.id).await;
    sweep_once(&db, crate::oltp()).await.expect("sweep");
    assert_eq!(installs_in(&db, org.id).await.len(), 1);

    set_default(&db, app.id, false).await;
    let later = seed_org(&db, "later").await;
    seed_workspace(&db, later.id).await;
    sweep_once(&db, crate::oltp()).await.expect("sweep again");
    assert_eq!(installs_in(&db, org.id).await.len(), 1, "an install stays");
    assert!(installs_in(&db, later.id).await.is_empty(), "no new ones");
}
