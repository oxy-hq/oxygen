//! The staff Catalog page's API (`admin::apps::catalog_console`,
//! `internal-docs/catalog-apps.md` §2.6), against the real handlers.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use entity::{apps, users};
use oxy_access::staff::admin_scope::AdminScope;
use oxy_api_custom_apps::admin::apps::catalog_console::{
    DefaultBody, InstallBody, install_into_org, list_catalog, refresh_install, retire, set_default,
};
use oxy_authz::AuthenticatedUser;
use oxy_server::dev::seed::fixture as seed;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use oxy_surface_core::audit::RequestActor;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
};
use uuid::Uuid;

use super::catalog_installs::{list, seed_global_owner, seed_org, seed_workspace, seeded_app};
use crate::common::{Schema, examples_path, test_db_with};

struct Catalog {
    db: DatabaseConnection,
    staff: AuthenticatedUser,
    app: apps::Model,
}

async fn catalog() -> Catalog {
    // Every migrator: Retire deletes installs, which reads the OLTP control
    // plane and queues a usage purge, as `custom_app_deletion` does.
    let db = test_db_with(Schema::All).await;
    seed::seed_demo(Some(examples_path())).await.expect("seed");
    let staff = seed_global_owner(&db).await;
    let app = seeded_app(&db).await;
    list(&staff, app.id).await.expect("list");
    Catalog { db, staff, app }
}

/// The reach the staff gate records for `user`, for a handler called directly.
async fn scope_of(db: &DatabaseConnection, user: &AuthenticatedUser) -> AdminScope {
    AdminScope::resolve(db, user)
        .await
        .expect("the grant is readable in a test")
}

fn actor(user: &AuthenticatedUser) -> RequestActor {
    RequestActor::session(user.clone())
}

async fn installs_of(db: &DatabaseConnection, app_id: Uuid) -> Vec<apps::Model> {
    oxy_custom_apps::catalog::installs_of(db, app_id)
        .await
        .expect("installs")
}

async fn install_into(c: &Catalog, org_id: Uuid) -> Result<Uuid, StatusCode> {
    install_into_org(
        (RefuseSandboxAgent, State(crate::publisher())),
        (scope_of(&c.db, &c.staff).await, actor(&c.staff)),
        None,
        Path(c.app.id),
        Json(InstallBody { org_id }),
    )
    .await
    .map(|Json(row)| row.install_id)
    .map_err(|(status, _)| status)
}

#[tokio::test]
async fn the_catalog_lists_apps_with_their_installs_and_missing_orgs() {
    let c = catalog().await;
    let installed = seed_org(&c.db, "installed").await;
    seed_workspace(&c.db, installed.id).await;
    let waiting = seed_org(&c.db, "waiting").await;
    seed_workspace(&c.db, waiting.id).await;
    let bare = seed_org(&c.db, "bare").await;
    install_into(&c, installed.id).await.expect("install");
    set_default_flag(&c.db, c.app.id).await;

    let Json(entries) = list_catalog(scope_of(&c.db, &c.staff).await)
        .await
        .expect("list the catalog");
    let entry = entries
        .iter()
        .find(|e| e.app_id == c.app.id)
        .expect("the listed app is there");
    assert!(entry.is_default);
    assert_eq!(
        entry.writer,
        format!("app:cat__{}", c.app.id.simple()),
        "the writer an operator provisions"
    );
    let row = entry
        .installs
        .iter()
        .find(|i| i.org_id == installed.id)
        .expect("the install is listed");
    assert_eq!(row.store, "ready", "the seeded app declares no OLTP files");
    let reason = |org: Uuid| {
        entry
            .not_installed
            .iter()
            .find(|o| o.org_id == org)
            .map(|o| o.reason)
    };
    assert_eq!(reason(waiting.id), Some("pending"));
    assert_eq!(reason(bare.id), Some("no_workspace"));
    assert_eq!(reason(installed.id), None);
}

/// The flag as the Default switch writes it, without the background install.
async fn set_default_flag(db: &DatabaseConnection, app_id: Uuid) {
    entity::catalog_apps::ActiveModel {
        app_id: ActiveValue::Unchanged(app_id),
        is_default: ActiveValue::Set(true),
        ..Default::default()
    }
    .update(db)
    .await
    .expect("set default");
}

#[tokio::test]
async fn default_on_installs_everywhere() {
    let c = catalog().await;
    let org = seed_org(&c.db, "everywhere").await;
    seed_workspace(&c.db, org.id).await;
    let (status, Json(entry)) = set_default(
        RefuseSandboxAgent,
        (scope_of(&c.db, &c.staff).await, actor(&c.staff)),
        None,
        Path(c.app.id),
        Json(DefaultBody { default: true }),
    )
    .await
    .expect("turn default on");
    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(entry.is_default);
    // Nothing starts from the request: the fleet-claimed sweep installs it.
    oxy_api_custom_apps::catalog_installs::sweep::sweep_once(&c.db, crate::oltp())
        .await
        .expect("sweep");
    assert!(
        installs_of(&c.db, c.app.id)
            .await
            .iter()
            .any(|i| i.org_id == org.id),
        "the default app reached the org"
    );
}

#[tokio::test]
async fn default_on_is_refused_to_a_grant_that_does_not_reach_every_org() {
    let c = catalog().await;
    let org = seed_org(&c.db, "elsewhere").await;
    seed_workspace(&c.db, org.id).await;
    let operator = scoped_operator(&c.db, &[c.app.org_id]).await;
    let refused = set_default(
        RefuseSandboxAgent,
        (scope_of(&c.db, &operator).await, actor(&operator)),
        None,
        Path(c.app.id),
        Json(DefaultBody { default: true }),
    )
    .await;
    assert_eq!(refused.err().map(|(s, _)| s), Some(StatusCode::FORBIDDEN));
    let listing = oxy_custom_apps::catalog::listing(&c.db, c.app.id)
        .await
        .expect("listing")
        .expect("listed");
    assert!(!listing.is_default, "the flag is unchanged");
    oxy_api_custom_apps::catalog_installs::sweep::sweep_once(&c.db, crate::oltp())
        .await
        .expect("sweep");
    assert!(installs_of(&c.db, c.app.id).await.is_empty(), "no installs");
}

#[tokio::test]
async fn install_into_one_org() {
    let c = catalog().await;
    let org = seed_org(&c.db, "one").await;
    let workspace = seed_workspace(&c.db, org.id).await;
    let id = install_into(&c, org.id).await.expect("install");
    let row = apps::Entity::find_by_id(id)
        .one(&c.db)
        .await
        .expect("read")
        .expect("the install exists");
    assert_eq!(row.project_id, workspace);
    assert!(row.published_at.is_some());
    assert_eq!(
        install_into(&c, org.id).await,
        Ok(id),
        "installing twice is one install"
    );

    let bare = seed_org(&c.db, "no-ws").await;
    assert_eq!(install_into(&c, bare.id).await, Err(StatusCode::CONFLICT));
}

#[tokio::test]
async fn refresh_answers_the_installs_state() {
    let c = catalog().await;
    let org = seed_org(&c.db, "refresh").await;
    seed_workspace(&c.db, org.id).await;
    let id = install_into(&c, org.id).await.expect("install");
    let Json(row) = refresh_install(
        (RefuseSandboxAgent, State(crate::publisher())),
        scope_of(&c.db, &c.staff).await,
        None,
        Path((c.app.id, id)),
    )
    .await
    .expect("refresh");
    assert_eq!(row.store, "ready");
    let other = refresh_install(
        (RefuseSandboxAgent, State(crate::publisher())),
        scope_of(&c.db, &c.staff).await,
        None,
        Path((Uuid::new_v4(), id)),
    )
    .await;
    assert_eq!(other.err().map(|(s, _)| s), Some(StatusCode::NOT_FOUND));
}

#[tokio::test]
async fn retire_removes_every_install_and_unlists() {
    let c = catalog().await;
    for prefix in ["retire-a", "retire-b"] {
        let org = seed_org(&c.db, prefix).await;
        seed_workspace(&c.db, org.id).await;
        install_into(&c, org.id).await.expect("install");
    }
    set_default_flag(&c.db, c.app.id).await;
    let status = retire(
        RefuseSandboxAgent,
        scope_of(&c.db, &c.staff).await,
        actor(&c.staff),
        None,
        (
            axum::extract::State(oxy_server::custom_apps_domain_routes()),
            axum::extract::State(oxy_server::runtime_host::task_queue()),
            Path(c.app.id),
        ),
    )
    .await
    .expect("retire");
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(installs_of(&c.db, c.app.id).await.is_empty());
    assert!(
        oxy_custom_apps::catalog::listing(&c.db, c.app.id)
            .await
            .expect("listing")
            .is_none(),
        "unlisted"
    );
}

/// A staff user whose grant reaches `orgs` only.
async fn scoped_operator(db: &DatabaseConnection, orgs: &[Uuid]) -> AuthenticatedUser {
    let id = Uuid::new_v4();
    let email = format!("operator-{id}@example.com");
    users::ActiveModel {
        id: ActiveValue::Set(id),
        email: ActiveValue::Set(Some(email.clone())),
        name: ActiveValue::Set("Operator".into()),
        email_verified: ActiveValue::Set(true),
        status: ActiveValue::Set(users::UserStatus::Active),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed operator");
    let grant = Uuid::new_v4();
    entity::app_admins::ActiveModel {
        id: ActiveValue::Set(grant),
        email: ActiveValue::Set(email.clone()),
        granted_by: ActiveValue::Set(None),
        created_at: ActiveValue::NotSet,
        role: ActiveValue::Set("app_operator".to_string()),
        scope_all: ActiveValue::Set(false),
        updated_at: ActiveValue::NotSet,
    }
    .insert(db)
    .await
    .expect("seed the grant");
    for org in orgs {
        entity::app_admin_scope_orgs::ActiveModel {
            id: ActiveValue::Set(Uuid::new_v4()),
            app_admin_id: ActiveValue::Set(grant),
            org_id: ActiveValue::Set(*org),
            created_at: ActiveValue::NotSet,
            created_by: ActiveValue::Set(None),
        }
        .insert(db)
        .await
        .expect("seed the grant's scope");
    }
    AuthenticatedUser {
        id,
        email: Some(email),
        name: "Operator".into(),
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential: None,
    }
}

#[tokio::test]
async fn retire_refused_outside_scope() {
    let c = catalog().await;
    let mine = seed_org(&c.db, "mine").await;
    seed_workspace(&c.db, mine.id).await;
    let theirs = seed_org(&c.db, "theirs").await;
    seed_workspace(&c.db, theirs.id).await;
    install_into(&c, mine.id).await.expect("install mine");
    install_into(&c, theirs.id).await.expect("install theirs");
    let operator = scoped_operator(&c.db, &[mine.id, c.app.org_id]).await;
    let refused = retire(
        RefuseSandboxAgent,
        scope_of(&c.db, &operator).await,
        actor(&operator),
        None,
        (
            axum::extract::State(oxy_server::custom_apps_domain_routes()),
            axum::extract::State(oxy_server::runtime_host::task_queue()),
            Path(c.app.id),
        ),
    )
    .await;
    assert_eq!(refused.err().map(|(s, _)| s), Some(StatusCode::FORBIDDEN));
    assert_eq!(
        installs_of(&c.db, c.app.id).await.len(),
        2,
        "nothing removed"
    );
    assert!(
        apps::Entity::find()
            .filter(apps::Column::OrgId.eq(theirs.id))
            .one(&c.db)
            .await
            .expect("read")
            .is_some()
    );
}
