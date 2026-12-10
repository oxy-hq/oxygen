//! Catalog app installs end to end (`oxy_custom_apps::catalog`,
//! `internal-docs/catalog-apps.md`): an app built once in its publisher's org,
//! served into another org by an install row that has no builds of its own.
//!
//! What each test pins is a seam the unit tests cannot see:
//!
//! - the page an install serves is the catalog app's build, under the install's
//!   identity and base path, to a member of the installing org who has no
//!   standing in the publisher's;
//! - the console's create, PATCH, unlist and delete hold the install's
//!   invariants against the real handlers;
//! - a publish to an install is refused, even from the installing org's own
//!   Admin, and writes nothing;
//! - an install's functions resolve no build, though its catalog app has one.
//!
//! Nextest gives each test its own process, so `OXY_OWNER` set here reaches no
//! other test.

use crate::publishing::publish;
use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use chrono::Utc;
use entity::{
    app_builds, apps, org_members, org_members::OrgRole, organizations, users, workspaces,
};
use flate2::{Compression, write::GzEncoder};
use oxy_api_custom_apps::admin::apps::catalog::{get_catalog, list_app, unlist_app};
use oxy_api_custom_apps::admin::apps::handlers::{create_app, delete_app, get_app, update_app};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_authz::AuthenticatedUser;
use oxy_server::custom_apps_publish_door::custom_apps_publish::{
    OrgRef, PublishError, PublishInput,
};
use oxy_server::dev::seed::fixture as seed;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use oxy_surface_core::audit::RequestActor;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
};
use serde_json::json;
use uuid::Uuid;

use super::custom_app_platform_runtime::{add_guest_to_org, get};
use crate::common::{APP_SLUG, Schema, examples_path, test_db, test_db_with};

// ── Fixtures ─────────────────────────────────────────────────────────────────

pub(super) async fn seed_org(db: &DatabaseConnection, prefix: &str) -> organizations::Model {
    let id = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(id),
        name: ActiveValue::Set(format!("{prefix} org")),
        slug: ActiveValue::Set(format!("{prefix}-{}", &id.simple().to_string()[..10])),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org")
}

pub(super) async fn seed_workspace(db: &DatabaseConnection, org_id: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: ActiveValue::Set(id),
        name: ActiveValue::Set(format!("ws-{id}")),
        org_id: ActiveValue::Set(Some(org_id)),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    id
}

/// The staff user `OXY_OWNER` names: Global Owner standing, scope over every
/// org.
pub(super) async fn seed_global_owner(db: &DatabaseConnection) -> AuthenticatedUser {
    let user_id = Uuid::new_v4();
    let email = format!("staff-{user_id}@example.com");
    let owner = users::ActiveModel {
        id: ActiveValue::Set(user_id),
        email: ActiveValue::Set(Some(email.clone())),
        name: ActiveValue::Set("Staff".into()),
        picture: ActiveValue::Set(None),
        email_verified: ActiveValue::Set(true),
        status: ActiveValue::Set(users::UserStatus::Active),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed staff user");
    // SAFETY: process-per-test (asserted by `test_db`), before any request runs.
    unsafe { std::env::set_var("OXY_OWNER", &email) };
    AuthenticatedUser {
        id: owner.id,
        email: owner.email,
        name: owner.name,
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential: None,
    }
}

pub(super) async fn seeded_app(db: &DatabaseConnection) -> apps::Model {
    apps::Entity::find()
        .filter(apps::Column::Slug.eq(APP_SLUG))
        .one(db)
        .await
        .expect("apps")
        .expect("the seeded app exists")
}

async fn reload(db: &DatabaseConnection, id: Uuid) -> Option<apps::Model> {
    apps::Entity::find_by_id(id)
        .one(db)
        .await
        .expect("reload app")
}

pub(super) type Refused = (StatusCode, String);

/// A console refusal as `(status, message)`. A macro because the body's type
/// is private to the console.
macro_rules! refused {
    () => {
        |(status, Json(body))| (status, body.message)
    };
}

pub(super) async fn list(staff: &AuthenticatedUser, app_id: Uuid) -> Result<(), Refused> {
    list_app(
        RefuseSandboxAgent,
        oxy_access::staff::admin_scope::AdminScope::unbounded(),
        RequestActor::session(staff.clone()),
        None,
        Path(app_id),
    )
    .await
    .map(|_| ())
    .map_err(refused!())
}

async fn unlist(staff: &AuthenticatedUser, app_id: Uuid) -> Result<(), Refused> {
    unlist_app(
        RefuseSandboxAgent,
        oxy_access::staff::admin_scope::AdminScope::unbounded(),
        RequestActor::session(staff.clone()),
        None,
        Path(app_id),
    )
    .await
    .map(|_| ())
    .map_err(refused!())
}

/// Create an install of `catalog_app_id` in `org_id` through the console.
pub(super) async fn install(
    _staff: &AuthenticatedUser,
    catalog_app_id: Uuid,
    org_id: Uuid,
    project_id: Uuid,
    slug: &str,
) -> Result<Uuid, Refused> {
    let req = serde_json::from_value(json!({
        "name": "Installed App",
        "slug": slug,
        "org_id": org_id,
        "project_id": project_id,
        "source": { "type": "catalog", "catalog_app_id": catalog_app_id },
    }))
    .expect("a valid CreateAppRequest body");
    create_app(
        (RefuseSandboxAgent, axum::extract::State(crate::publisher())),
        oxy_access::staff::admin_scope::AdminScope::unbounded(),
        Json(req),
    )
    .await
    .map(|Json(resp)| resp.id)
    .map_err(refused!())
}

/// Make the install serve production to its org's members, as the console's
/// Publish does for any app.
pub(super) async fn publish_install(db: &DatabaseConnection, id: Uuid) {
    apps::ActiveModel {
        id: ActiveValue::Unchanged(id),
        published_at: ActiveValue::Set(Some(Utc::now().fixed_offset())),
        ..Default::default()
    }
    .update(db)
    .await
    .expect("publish install");
    oxy_custom_apps::cache::invalidate_app_resolution_cache_for_app(id);
}

// ── Serving ──────────────────────────────────────────────────────────────────

/// The seeded app, listed, and a published install of it in a new org whose
/// only member is the guest the serve path authenticates as.
struct Served {
    db: DatabaseConnection,
    staff: AuthenticatedUser,
    org: organizations::Model,
    workspace: Uuid,
    install_id: Uuid,
    /// The catalog app's production build.
    published: Uuid,
}

impl Served {
    fn base(&self) -> String {
        format!("/customer-apps/{}/starter", self.org.slug)
    }
}

async fn served() -> Served {
    let db = test_db().await;
    seed::seed_demo(Some(examples_path())).await.expect("seed");
    let staff = seed_global_owner(&db).await;
    let catalog_app = seeded_app(&db).await;
    let published =
        oxy_api_custom_apps::custom_apps_environments::fixed_pointers(&db, catalog_app.id)
            .await
            .expect("pointers")
            .production
            .expect("the seeded app is published");
    let org = seed_org(&db, "installer").await;
    let workspace = seed_workspace(&db, org.id).await;
    add_guest_to_org(&db, org.id).await;
    list(&staff, catalog_app.id).await.expect("list");
    let install_id = install(&staff, catalog_app.id, org.id, workspace, "starter")
        .await
        .expect("install");
    publish_install(&db, install_id).await;
    Served {
        db,
        staff,
        org,
        workspace,
        install_id,
        published,
    }
}

/// The first script the page names, as the browser resolves it: the seeded
/// bundle names its assets relative to the document.
fn first_script(page: &str, base: &str) -> String {
    let src = page
        .split("src=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .find(|src| src.ends_with(".js"))
        .unwrap_or_else(|| panic!("the page names no script: {page}"));
    if src.starts_with('/') {
        assert!(
            src.starts_with(&format!("{base}/")),
            "the script is named outside the install's base: {src}"
        );
        return src.to_string();
    }
    format!("{base}/{src}")
}

#[tokio::test]
async fn an_install_serves_its_catalog_apps_build_under_its_own_identity() {
    let s = served().await;
    let base = s.base();
    let page = get(&format!("{base}/")).await;
    assert_eq!(page.status, StatusCode::OK, "body: {}", page.body);
    for expected in [
        format!("\"appId\":\"{}\"", s.install_id),
        format!("\"orgSlug\":\"{}\"", s.org.slug),
        format!("\"projectId\":\"{}\"", s.workspace),
        format!("\"basePath\":\"{base}/\""),
        format!("\"buildId\":\"{}\"", s.published),
    ] {
        assert!(
            page.body.contains(&expected),
            "lacks {expected}: {}",
            page.body
        );
    }
    // The build bakes the catalog app's base. Every URL in the document must be
    // the install's, or the browser would ask the publisher's org for assets.
    assert!(
        !page
            .body
            .contains(&format!("/customer-apps/local/{APP_SLUG}/")),
        "the install's page still names the catalog app's base: {}",
        page.body
    );
    // An asset the page names resolves under the install, from the catalog
    // app's stored build.
    let script = first_script(&page.body, &base);
    let fetched = get(&script).await;
    assert_eq!(
        fetched.status,
        StatusCode::OK,
        "asset {script}: {}",
        fetched.body
    );
}

#[tokio::test]
async fn an_installs_health_is_its_catalog_apps_build() {
    let s = served().await;
    let health = oxy_server::custom_apps_serve_door::serve::health::get_health(
        Path((s.org.slug.clone(), "starter".to_string())),
        axum::http::HeaderMap::new(),
    )
    .await;
    let status = health.status();
    let body = axum::body::to_bytes(health.into_body(), 1024 * 1024)
        .await
        .expect("health body");
    let body = String::from_utf8_lossy(&body);
    assert_eq!(status, StatusCode::OK, "health: {body}");
    assert!(
        body.contains("\"oxy_app_health\":\"pass\""),
        "health: {body}"
    );
}

/// An install's pictures are its catalog app's build's, under the install's
/// base, pinned to that build so the serve path answers them `immutable`.
#[tokio::test]
async fn an_installs_pictures_are_pinned_to_the_build_it_serves() {
    let s = served().await;
    let Json(detail) = get_app(
        oxy_access::staff::admin_scope::AdminScope::unbounded(),
        Path(s.install_id),
    )
    .await
    .expect("detail");
    let icon = detail.icon_url.expect("the seeded manifest names an icon");
    assert_eq!(
        icon,
        format!("{}/icon.svg?v={}", s.base(), s.published),
        "the install's icon is not pinned to the build it serves"
    );
    let fetched = get(&icon).await;
    assert_eq!(fetched.status, StatusCode::OK, "icon: {}", fetched.body);
    let cache = fetched
        .headers
        .get(axum::http::header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(cache.contains("immutable"), "icon cache-control: {cache}");
}

#[tokio::test]
async fn an_installs_members_cannot_open_the_catalog_app_itself() {
    let _s = served().await;
    let publisher_page = get(&format!("/customer-apps/local/{APP_SLUG}/")).await;
    assert_ne!(
        publisher_page.status,
        StatusCode::OK,
        "a member of the installing org opened the publisher's app"
    );
}

/// Off the route (a schedule, a webhook, an event, a queued job) its
/// functions run nothing, though the catalog app's production build has a
/// pointer: those need the install's own data homes and schedules. A route
/// call does run it (`catalog_install_functions`).
#[tokio::test]
async fn an_install_runs_no_functions_off_the_route() {
    let s = served().await;
    let install = reload(&s.db, s.install_id).await.expect("install row");
    let resolved = oxy_custom_apps::env_resolve::resolve_function_environment(
        &s.db,
        &install,
        &AppEnvironment::Production,
    )
    .await
    .expect("resolve");
    assert_eq!(resolved.build_id, None);
}

/// An install of an app whose listing is gone (a row written by hand) serves
/// nothing rather than whatever the app's pointers name.
#[tokio::test]
async fn an_install_of_an_unlisted_app_serves_nothing() {
    let db = test_db().await;
    seed::seed_demo(Some(examples_path())).await.expect("seed");
    let catalog_app = seeded_app(&db).await;
    let org = seed_org(&db, "unlisted").await;
    let workspace = seed_workspace(&db, org.id).await;
    add_guest_to_org(&db, org.id).await;
    let install = seed_app(&db, org.id, workspace, "starter", "catalog").await;
    let mut active: apps::ActiveModel = install.into();
    active.source_config = ActiveValue::Set(json!({ "catalog_app_id": catalog_app.id }));
    active.published_at = ActiveValue::Set(Some(Utc::now().fixed_offset()));
    active.update(&db).await.expect("point the install by hand");

    let page = get(&format!("/customer-apps/{}/starter/", org.slug)).await;
    assert_eq!(page.status, StatusCode::NOT_FOUND, "body: {}", page.body);
}

// ── The console ──────────────────────────────────────────────────────────────

/// A row of `source_type` in `org_id`. A `catalog` row is given a config that
/// names nothing; the caller points it.
pub(super) async fn seed_app(
    db: &DatabaseConnection,
    org_id: Uuid,
    project_id: Uuid,
    slug: &str,
    source_type: &str,
) -> apps::Model {
    apps::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        slug: ActiveValue::Set(slug.into()),
        name: ActiveValue::Set(slug.to_uppercase()),
        org_id: ActiveValue::Set(org_id),
        project_id: ActiveValue::Set(project_id),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("oxy-hq/customer-apps".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set(source_type.into()),
        source_config: ActiveValue::Set(json!({})),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app")
}

/// A publisher org with an app of builds, an installing org, and staff.
/// Every migrator: delete reads the OLTP control-plane tables and queues a
/// usage purge on the task queue, as `custom_app_deletion` does.
struct Console {
    db: DatabaseConnection,
    staff: AuthenticatedUser,
    catalog_app_id: Uuid,
    installer: organizations::Model,
    installer_ws: Uuid,
}

impl Console {
    async fn install(&self, catalog_app_id: Uuid, slug: &str) -> Result<Uuid, Refused> {
        install(
            &self.staff,
            catalog_app_id,
            self.installer.id,
            self.installer_ws,
            slug,
        )
        .await
    }

    /// The catalog app, listed, and one install of it.
    async fn installed(&self) -> Uuid {
        list(&self.staff, self.catalog_app_id).await.expect("list");
        self.install(self.catalog_app_id, "hr")
            .await
            .expect("install")
    }

    async fn delete(&self, id: Uuid) -> Result<(), Refused> {
        delete_app(
            RefuseSandboxAgent,
            oxy_access::staff::admin_scope::AdminScope::unbounded(),
            RequestActor::session(self.staff.clone()),
            (
                axum::extract::State(oxy_server::custom_apps_domain_routes()),
                axum::extract::State(oxy_server::runtime_host::task_queue()),
            ),
            Path(id),
        )
        .await
        .map(|_| ())
        .map_err(refused!())
    }

    async fn patch_source(&self, id: Uuid, source: serde_json::Value) -> Result<(), Refused> {
        let req = serde_json::from_value(json!({ "source": source })).expect("UpdateAppRequest");
        update_app(
            RefuseSandboxAgent,
            AuthenticatedUserExtractor(self.staff.clone()),
            oxy_access::staff::admin_scope::AdminScope::unbounded(),
            (
                axum::extract::State(oxy_server::custom_apps_domain_routes()),
                Path(id),
            ),
            Json(req),
        )
        .await
        .map(|_| ())
        .map_err(refused!())
    }
}

async fn console() -> Console {
    let db = test_db_with(Schema::All).await;
    let staff = seed_global_owner(&db).await;
    let publisher = seed_org(&db, "publisher").await;
    let publisher_ws = seed_workspace(&db, publisher.id).await;
    let installer = seed_org(&db, "installer").await;
    let installer_ws = seed_workspace(&db, installer.id).await;
    let catalog_app_id = seed_app(&db, publisher.id, publisher_ws, "hr", "s3")
        .await
        .id;
    Console {
        db,
        staff,
        catalog_app_id,
        installer,
        installer_ws,
    }
}

#[tokio::test]
async fn only_a_listed_app_is_installed() {
    let c = console().await;
    let (status, message) = c
        .install(c.catalog_app_id, "hr")
        .await
        .expect_err("an unlisted app cannot be installed");
    assert_eq!(status, StatusCode::CONFLICT, "{message}");

    list(&c.staff, c.catalog_app_id).await.expect("list");
    list(&c.staff, c.catalog_app_id)
        .await
        .expect("listing again changes nothing");
    let id = c.install(c.catalog_app_id, "hr").await.expect("install");
    let row = reload(&c.db, id).await.expect("install row");
    assert_eq!(
        (row.source_type.as_str(), row.org_id),
        ("catalog", c.installer.id)
    );
}

#[tokio::test]
async fn an_install_is_neither_listed_nor_installed() {
    let c = console().await;
    let install_id = c.installed().await;
    let (status, _) = list(&c.staff, install_id)
        .await
        .expect_err("listing an install");
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = c
        .install(install_id, "hr-2")
        .await
        .expect_err("installing an install");
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn the_listing_names_its_installs() {
    let c = console().await;
    let install_id = c.installed().await;
    let Json(listing) = get_catalog(
        oxy_access::staff::admin_scope::AdminScope::unbounded(),
        Path(c.catalog_app_id),
    )
    .await
    .map_err(refused!())
    .expect("get catalog");
    assert!(listing.listed);
    let installs: Vec<(Uuid, &str)> = listing
        .installs
        .iter()
        .map(|i| (i.id, i.org_slug.as_str()))
        .collect();
    assert_eq!(installs, vec![(install_id, c.installer.slug.as_str())]);
}

#[tokio::test]
async fn a_source_never_changes_to_or_from_an_install() {
    let c = console().await;
    let install_id = c.installed().await;
    let to_s3 = c.patch_source(install_id, json!({ "type": "s3" })).await;
    let to_install = c
        .patch_source(
            c.catalog_app_id,
            json!({ "type": "catalog", "catalog_app_id": Uuid::new_v4() }),
        )
        .await;
    for refused in [to_s3, to_install] {
        let (status, message) = refused.expect_err("a source change to or from an install");
        assert_eq!(status, StatusCode::BAD_REQUEST, "{message}");
    }
    let row = reload(&c.db, install_id).await.expect("install");
    assert_eq!(row.source_type, "catalog");
}

#[tokio::test]
async fn an_installed_app_is_neither_unlisted_nor_deleted() {
    let c = console().await;
    let install_id = c.installed().await;
    let (status, message) = unlist(&c.staff, c.catalog_app_id)
        .await
        .expect_err("unlisting an app with installs");
    assert_eq!(status, StatusCode::CONFLICT, "{message}");
    let (status, message) = c
        .delete(c.catalog_app_id)
        .await
        .expect_err("deleting a listed app");
    assert_eq!(status, StatusCode::CONFLICT, "{message}");
    assert!(reload(&c.db, c.catalog_app_id).await.is_some());

    // Delete the install, then unlist, then delete: each now goes through.
    c.delete(install_id).await.expect("delete install");
    unlist(&c.staff, c.catalog_app_id).await.expect("unlist");
    c.delete(c.catalog_app_id)
        .await
        .expect("delete catalog app");
}

// ── Publishing ───────────────────────────────────────────────────────────────

fn bundle() -> Vec<u8> {
    let html = b"<!doctype html><html><head><title>t</title></head><body></body></html>";
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    let mut header = tar::Header::new_gnu();
    header.set_size(html.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder
        .append_data(&mut header, "index.html", &html[..])
        .expect("append index.html");
    builder
        .into_inner()
        .expect("finish tar")
        .finish()
        .expect("finish gzip")
}

/// An Admin of `org_id`, who may publish that org's own apps: their id and
/// address.
async fn seed_org_admin(db: &DatabaseConnection, org_id: Uuid) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let email = format!("admin-{id}@example.com");
    users::ActiveModel {
        id: ActiveValue::Set(id),
        email: ActiveValue::Set(Some(email.clone())),
        name: ActiveValue::Set("Admin".into()),
        picture: ActiveValue::Set(None),
        email_verified: ActiveValue::Set(true),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed admin");
    org_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_id: ActiveValue::Set(org_id),
        user_id: ActiveValue::Set(id),
        role: ActiveValue::Set(OrgRole::Admin),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed admin membership");
    (id, email)
}

/// A draft publish of `slug` into `org_id` by `(user, email)`.
fn publish_input(
    org_id: Uuid,
    project_id: Uuid,
    slug: &str,
    (user, email): (Uuid, String),
) -> PublishInput {
    PublishInput {
        org_ref: Some(OrgRef::Id(org_id)),
        app_slug: slug.to_string(),
        project_id,
        branch: None,
        build_id: "build-1".to_string(),
        name: None,
        promote: false,
        tarball: bundle(),
        manifest: None,
        source_repo: None,
        commit_sha: None,
        published_by: Some(user),
        published_by_email: Some(email.clone()),
        publisher: Some(oxy_access::Caller::without_credential(user, &email)),
        machine_app_id: None,
        published_via: None,
        semantic_revision_id: None,
        confirm_schedule_removals: Vec::new(),
        sdk_version: None,
    }
}

#[tokio::test]
async fn nobody_publishes_to_an_install_not_even_its_orgs_admin() {
    let c = console().await;
    let install_id = c.installed().await;
    let admin = seed_org_admin(&c.db, c.installer.id).await;

    let err = publish(publish_input(c.installer.id, c.installer_ws, "hr", admin))
        .await
        .expect_err("a publish to an install");
    assert!(
        matches!(err, PublishError::CatalogInstall { .. }),
        "refused for the wrong reason: {err}"
    );
    assert_eq!(
        (err.status(), err.code()),
        (StatusCode::CONFLICT, Some("catalog_install"))
    );

    let builds = app_builds::Entity::find()
        .filter(app_builds::Column::AppId.eq(install_id))
        .all(&c.db)
        .await
        .expect("builds");
    assert!(builds.is_empty(), "a refused publish wrote a build row");
}

// ── A pinned install (§2.6) ──────────────────────────────────────────────────

/// Another build of the catalog app, as an older release would be: a copy of
/// the production build's row under a new id.
async fn another_build(db: &DatabaseConnection, of: Uuid) -> Uuid {
    let row = app_builds::Entity::find_by_id(of)
        .one(db)
        .await
        .expect("build")
        .expect("the production build exists");
    let id = Uuid::new_v4();
    let mut copy: app_builds::ActiveModel = row.into();
    copy.id = ActiveValue::Set(id);
    copy.build_id = ActiveValue::Set(format!("older-{}", id.simple()));
    copy.insert(db).await.expect("insert the older build");
    id
}

async fn serving_production(db: &DatabaseConnection, install_id: Uuid) -> Option<Uuid> {
    let install = reload(db, install_id).await.expect("the install exists");
    oxy_custom_apps::catalog::serving_builds(db, &install, &Default::default())
        .await
        .expect("serving builds")
        .environments
        .production
}

#[tokio::test]
async fn an_unpinned_install_serves_the_catalog_production() {
    let s = served().await;
    assert_eq!(
        serving_production(&s.db, s.install_id).await,
        Some(s.published)
    );
}

#[tokio::test]
async fn a_pinned_install_serves_its_pinned_build() {
    use oxy_custom_apps::catalog::install_state::{StoreState, record};
    let s = served().await;
    let older = another_build(&s.db, s.published).await;
    let install = reload(&s.db, s.install_id).await.expect("install");
    record(
        &s.db,
        &install,
        StoreState::Failed,
        Some(older),
        Some("0002 failed".into()),
    )
    .await
    .expect("record the failed state");
    assert_eq!(serving_production(&s.db, s.install_id).await, Some(older));
}

#[tokio::test]
async fn the_batch_agrees_with_the_single_read() {
    use oxy_custom_apps::catalog::install_state::{StoreState, record};
    let s = served().await;
    let older = another_build(&s.db, s.published).await;
    let install = reload(&s.db, s.install_id).await.expect("install");
    record(&s.db, &install, StoreState::Failed, Some(older), None)
        .await
        .expect("record");
    let batch = oxy_custom_apps::catalog::serving_environments_batch(&s.db, &[install])
        .await
        .expect("batch");
    assert_eq!(batch[&s.install_id].production, Some(older));
    assert_eq!(serving_production(&s.db, s.install_id).await, Some(older));
}
