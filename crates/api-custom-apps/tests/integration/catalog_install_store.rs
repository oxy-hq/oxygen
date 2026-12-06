//! A catalog install's own OLTP store (`internal-docs/catalog-apps.md` §2.1):
//! installing applies the catalog build's migrations to the store named after
//! the catalog app in the installing org, and the
//! install's functions read and write it, and read the installing org's
//! people, through `ctx.oltp` and `ctx.org`.
//!
//! The store itself is an operator's to provision: an install into an org
//! without one waits for it (`needs_store`, §2.6), and once it exists a
//! refresh applies the catalog app's files. Its ledger is the store's, so a
//! second install of the app in the same org finds the tables there. A
//! release an install's store does not take leaves that install on the build
//! it had, and the next release that applies frees it.

use agentic_connector::{DatabaseConnector, PostgresConnector};
use axum::http::StatusCode;
use futures::FutureExt as _;
use oxy_api_custom_apps::catalog_installs::refresh_store;
use oxy_api_custom_apps::catalog_installs::sweep::sweep_once;
use oxy_custom_apps::catalog::install_state::{StoreState, state_of};
use serde_json::json;
use uuid::Uuid;

use super::catalog_installs::{install, list, publish_install, seed_global_owner};
use crate::custom_app_functions_fixture::{
    FunctionSpec, Tenant, call_function_in, seeded_tenant, throwaway_org,
};
use crate::custom_app_functions_shape_zoo::{compile, write_config};
use crate::custom_app_functions_shape_zoo_oltp::AppStore;
use crate::sandbox_publish::{bundle, input};

const INSTALL: &str = "notes";
const NOTES_TABLE: &[u8] = b"create table notes (id serial primary key, body text not null);";
const TAGS_TABLE: &[u8] = b"create table tags (id int);";

/// Writes a note to the app's store, then answers with every note there and
/// how many people the org has.
const NOTES_JS: &str = r#"
export default async (req, ctx) => {
  const { body } = JSON.parse(req.body || "{}");
  await ctx.oltp.exec("insert into notes (body) values ($1)", [body]);
  const notes = await ctx.oltp.query("select body from notes order by id");
  const { total } = await ctx.org.people();
  return Response.json({ notes: notes.map((n) => n.body), people: total });
};
"#;

fn functions() -> Vec<FunctionSpec> {
    vec![FunctionSpec {
        name: "notes",
        manifest: json!({
            "route": true,
            "timeoutSeconds": 60,
            "oltp": { "enabled": true },
            "org": { "read": true }
        }),
        js: NOTES_JS,
    }]
}

/// The catalog app, published live in `publisher`'s `workspace` with its
/// migration, which its promote applies to its own store there.
async fn publish_catalog_app(publisher: &Tenant, slug: &str, workspace: Uuid) -> Uuid {
    release(
        publisher,
        slug,
        workspace,
        "notes-1",
        &[("migrations/0001_notes.sql", NOTES_TABLE)],
    )
    .await
}

/// A promoting publish of `build` with `files`: production moves, and every
/// install's store is brought to the files first. The catalog app's id.
async fn release(
    publisher: &Tenant,
    slug: &str,
    workspace: Uuid,
    build: &str,
    files: &[(&str, &[u8])],
) -> Uuid {
    let tarball = bundle(
        slug,
        &functions(),
        json!({ "migrations": { "dir": "migrations" } }),
        files,
    );
    let mut publishing = input(publisher, slug, build, tarball);
    publishing.project_id = workspace;
    publishing.promote = true;
    crate::publishing::publish(publishing)
        .await
        .expect("the catalog app publishes and migrates its own store")
        .app_id
}

/// The catalog app's production build.
async fn production(publisher: &Tenant, catalog_app_id: Uuid) -> Uuid {
    oxy_custom_apps::environments::fixed_pointers(&publisher.db, catalog_app_id)
        .await
        .expect("pointers")
        .production
        .expect("a production build")
}

/// Install the listed catalog app into `installer`'s `workspace` as `slug`,
/// published to its members.
async fn install_as(installer: &Tenant, catalog_app_id: Uuid, workspace: Uuid, slug: &str) {
    let staff = seed_global_owner(&installer.db).await;
    let install_id = install(&staff, catalog_app_id, installer.org_id, workspace, slug)
        .await
        .expect("an org with the store installs, and its migrations apply");
    publish_install(&installer.db, install_id).await;
}

/// The writer every install of `catalog_app_id` owns.
fn install_writer(catalog_app_id: Uuid) -> oxy_oltp::WriterRef {
    oxy_oltp::WriterRef::app(oxy_oltp::catalog_writer::catalog_writer_name(
        catalog_app_id,
    ))
    .expect("valid")
}

/// An install into an org with no store waits for it; once the operator has
/// provisioned it, a refresh applies the catalog app's files.
async fn install_then_provision(
    installer: &Tenant,
    store: &AppStore,
    catalog_app_id: Uuid,
    workspace: Uuid,
) {
    let staff = seed_global_owner(&installer.db).await;
    list(&staff, catalog_app_id).await.expect("list");
    let install_id = install(&staff, catalog_app_id, installer.org_id, workspace, INSTALL)
        .await
        .expect("an install no longer waits for its store");
    publish_install(&installer.db, install_id).await;
    assert_eq!(
        store_state(installer, install_id).await,
        StoreState::NeedsStore
    );
    // Opened before the store exists, the app answers that it is being set up.
    let call = call_function_in(
        &installer.org_slug,
        INSTALL,
        "notes",
        json!({ "body": "early" }),
    )
    .await;
    assert_eq!(call.status, StatusCode::SERVICE_UNAVAILABLE, "{}", call.raw);
    assert!(call.raw.contains("install_not_ready"), "{}", call.raw);

    store.provision(workspace).await;
    store
        .ensure_extra_writer(&install_writer(catalog_app_id), workspace)
        .await;
    // The sweep finds the store and applies the catalog app's files.
    sweep_once(&installer.db, crate::oltp())
        .await
        .expect("sweep");
    assert_eq!(store_state(installer, install_id).await, StoreState::Ready);
    let row = install_row(installer, install_id).await;
    assert_eq!(
        refresh_store((&installer.db, crate::oltp()), &row)
            .await
            .expect("refresh"),
        StoreState::Ready,
        "a refresh of a ready install stays ready"
    );
}

async fn install_row(t: &Tenant, install_id: Uuid) -> entity::apps::Model {
    use sea_orm::EntityTrait as _;
    entity::apps::Entity::find_by_id(install_id)
        .one(&t.db)
        .await
        .expect("read the install")
        .expect("the install exists")
}

async fn store_state(t: &Tenant, install_id: Uuid) -> StoreState {
    let row = state_of(&t.db, install_id)
        .await
        .expect("state")
        .expect("a state row");
    StoreState::parse(&row.store).expect("a known state")
}

async fn pinned(t: &Tenant, install_id: Uuid) -> Option<Uuid> {
    state_of(&t.db, install_id)
        .await
        .expect("state")
        .and_then(|row| row.pinned_build_id)
}

/// Run `sql` in the install's store as its writer, as a hand-made table would
/// have got there.
async fn exec_in_store(t: &Tenant, catalog_app_id: Uuid, sql: &str) {
    let conn = oxy_oltp::resolver::resolve_writer_connection_for_org(
        &t.db,
        t.org_id,
        &install_writer(catalog_app_id),
    )
    .await
    .expect("resolve the install's writer");
    let connector =
        PostgresConnector::from_dsn(&conn.dsn, conn.verify_tls).expect("writer connector");
    connector
        .execute_statement(sql)
        .await
        .expect("run the statement");
}

/// `body` written through the install `slug`'s function; its answer.
async fn write_note(installer: &Tenant, slug: &str, body: &str) -> serde_json::Value {
    let call = call_function_in(&installer.org_slug, slug, "notes", json!({ "body": body })).await;
    assert_eq!(call.status, StatusCode::OK, "stream: {}", call.raw);
    call.frame("data").cloned().expect("a data frame")
}

#[tokio::test]
async fn an_install_keeps_its_records_in_its_own_orgs_store() {
    let publisher = throwaway_org(&seeded_tenant().await).await;
    let installer = throwaway_org(&publisher).await;
    let slug = format!("catnotes-{}", &Uuid::new_v4().simple().to_string()[..8]);
    // The catalog app's own store, in its publisher's org, which its promote
    // migrates; and the installer's, dropped at the end.
    let own = AppStore::new(&publisher, &slug).await;
    let installed = AppStore::new(&installer, &slug).await;
    let root = write_config("  - name: duck\n    type: duckdb\n    path: notes.duckdb\n");
    let outcome = std::panic::AssertUnwindSafe(Box::pin(async {
        let publisher_workspace = compile(&publisher, root.path()).await;
        own.provision(publisher_workspace).await;
        let catalog_app_id = publish_catalog_app(&publisher, &slug, publisher_workspace).await;
        let workspace = compile(&installer, root.path()).await;
        install_then_provision(&installer, &installed, catalog_app_id, workspace).await;

        let data = write_note(&installer, INSTALL, "hi").await;
        assert_eq!(data["notes"], json!(["hi"]));
        assert!(data["people"].as_u64().is_some_and(|n| n >= 1), "{data}");

        // A second install of the app in the same org shares the store and its
        // ledger: nothing is applied again, and it reads the same notes.
        install_as(&installer, catalog_app_id, workspace, "notes-again").await;
        let data = write_note(&installer, "notes-again", "again").await;
        assert_eq!(data["notes"], json!(["hi", "again"]));
    }))
    .catch_unwind()
    .await;
    installed.cleanup().await;
    own.cleanup().await;
    drop(root);
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
async fn a_release_skips_storeless_installs_and_pins_failed_ones() {
    let publisher = throwaway_org(&seeded_tenant().await).await;
    let with_store = throwaway_org(&publisher).await;
    let without = throwaway_org(&publisher).await;
    let slug = format!("catpins-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let own = AppStore::new(&publisher, &slug).await;
    let installed = AppStore::new(&with_store, &slug).await;
    let root = write_config("  - name: duck\n    type: duckdb\n    path: notes.duckdb\n");
    let outcome = std::panic::AssertUnwindSafe(Box::pin(async {
        let publisher_workspace = compile(&publisher, root.path()).await;
        own.provision(publisher_workspace).await;
        let catalog_app_id = publish_catalog_app(&publisher, &slug, publisher_workspace).await;
        let first = production(&publisher, catalog_app_id).await;

        let workspace = compile(&with_store, root.path()).await;
        install_then_provision(&with_store, &installed, catalog_app_id, workspace).await;
        let failing = super::catalog_installs::install(
            &seed_global_owner(&without.db).await,
            catalog_app_id,
            without.org_id,
            compile(&without, root.path()).await,
            INSTALL,
        )
        .await
        .expect("install without a store");
        let with_store_install = install_row_by_slug(&with_store, INSTALL).await;

        // A table the release will try to create is already there, so this
        // org's store refuses release 2; the publisher's own takes it.
        exec_in_store(&with_store, catalog_app_id, "create table tags (id int)").await;
        let files = [
            ("migrations/0001_notes.sql", NOTES_TABLE),
            ("migrations/0002_tags.sql", TAGS_TABLE),
        ];
        release(&publisher, &slug, publisher_workspace, "notes-2", &files).await;
        assert_ne!(
            production(&publisher, catalog_app_id).await,
            first,
            "the release moved"
        );
        assert_eq!(
            store_state(&with_store, with_store_install).await,
            StoreState::Failed
        );
        assert_eq!(pinned(&with_store, with_store_install).await, Some(first));
        assert_eq!(store_state(&without, failing).await, StoreState::NeedsStore);
        assert_eq!(pinned(&without, failing).await, None);

        // A sweep (or Retry) brings the store to production's files, not the
        // pinned build's: still failing, it stays failed and pinned.
        sweep_once(&with_store.db, crate::oltp())
            .await
            .expect("sweep");
        assert_eq!(
            store_state(&with_store, with_store_install).await,
            StoreState::Failed
        );
        assert_eq!(pinned(&with_store, with_store_install).await, Some(first));

        // Cleared by hand, the next release applies and frees the install.
        exec_in_store(&with_store, catalog_app_id, "drop table tags").await;
        release(&publisher, &slug, publisher_workspace, "notes-3", &files).await;
        assert_eq!(
            store_state(&with_store, with_store_install).await,
            StoreState::Ready
        );
        assert_eq!(pinned(&with_store, with_store_install).await, None);
    }))
    .catch_unwind()
    .await;
    installed.cleanup().await;
    own.cleanup().await;
    drop(root);
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

async fn install_row_by_slug(t: &Tenant, slug: &str) -> Uuid {
    use sea_orm::{ColumnTrait as _, EntityTrait as _, QueryFilter as _};
    entity::apps::Entity::find()
        .filter(entity::apps::Column::OrgId.eq(t.org_id))
        .filter(entity::apps::Column::Slug.eq(slug))
        .one(&t.db)
        .await
        .expect("read the install")
        .expect("the install exists")
        .id
}
