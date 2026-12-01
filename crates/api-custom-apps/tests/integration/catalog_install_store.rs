//! A catalog install's own OLTP store (`internal-docs/catalog-apps.md` §2.1):
//! installing applies the catalog build's migrations to the store named after
//! the catalog app in the installing org, and the
//! install's functions read and write it, and read the installing org's
//! people, through `ctx.oltp` and `ctx.org`.
//!
//! The store itself is an operator's to provision: an install into an org
//! without one is refused, naming the command. Its ledger is the store's, so
//! a second install of the app in the same org finds the tables there.

use axum::http::StatusCode;
use futures::FutureExt as _;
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
    let tarball = bundle(
        slug,
        &functions(),
        json!({ "migrations": { "dir": "migrations" } }),
        &[("migrations/0001_notes.sql", NOTES_TABLE)],
    );
    let mut publishing = input(publisher, slug, "notes-1", tarball);
    publishing.project_id = workspace;
    publishing.promote = true;
    oxy_api_custom_apps::custom_apps_publish::publish(publishing)
        .await
        .expect("the catalog app publishes and migrates its own store")
        .app_id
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

/// An install into an org with no store is refused, naming the command that
/// makes it, and leaves no row; once the operator has provisioned it, the
/// install goes ahead.
async fn install_once_provisioned(
    installer: &Tenant,
    store: &AppStore,
    catalog_app_id: Uuid,
    workspace: Uuid,
) {
    let staff = seed_global_owner(&installer.db).await;
    list(&staff, catalog_app_id).await.expect("list");
    let (status, message) = install(&staff, catalog_app_id, installer.org_id, workspace, INSTALL)
        .await
        .expect_err("no store, no install");
    assert_eq!(status, StatusCode::CONFLICT, "{message}");
    assert!(message.contains("oxyc oltp provision"), "{message}");
    store.provision(workspace).await;
    store
        .ensure_extra_writer(&install_writer(catalog_app_id), workspace)
        .await;
    install_as(installer, catalog_app_id, workspace, INSTALL).await;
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
        install_once_provisioned(&installer, &installed, catalog_app_id, workspace).await;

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
