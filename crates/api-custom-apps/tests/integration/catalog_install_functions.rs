//! A catalog install's functions, called the way a browser calls them
//! (`internal-docs/catalog-apps.md` §2): a route call to an install runs its
//! catalog app's production build as the installing org, and a function that
//! declares a data home or a power an install cannot have yet is refused
//! before it runs.

use axum::http::StatusCode;
use serde_json::json;

use uuid::Uuid;

use super::catalog_installs::{install, list, publish_install, seed_global_owner};
use crate::common::demo_workspace_id;
use crate::custom_app_functions_fixture::{
    FunctionSpec, Tenant, call_function_in, invocations, publish_app, seeded_tenant, throwaway_org,
};
use crate::custom_app_functions_shape_zoo::{compile, write_config};

const CATALOG_APP: &str = "people";
const INSTALL: &str = "staff-directory";

/// Answers with who called it, from the installing org's request.
const WHOAMI_JS: &str = r#"
export default async (req, ctx) => {
  return Response.json({ caller: ctx.user.id });
};
"#;

/// Never runs on an install: it declares a power the install has not been
/// granted.
const KEEP_SECRET_JS: &str = r#"
export default async (req, ctx) => {
  await ctx.secrets.set("TOKEN", "x");
  return Response.json({ kept: true });
};
"#;

/// Asks to start an Airway run: a power with no manifest key, so it is
/// refused when called, not before.
const START_ELT_JS: &str = r#"
export default async (req, ctx) => {
  await ctx.airway.run("nightly");
  return Response.json({ started: true });
};
"#;

fn functions() -> Vec<FunctionSpec> {
    vec![
        FunctionSpec {
            name: "whoami",
            manifest: json!({ "route": true }),
            js: WHOAMI_JS,
        },
        FunctionSpec {
            name: "start-elt",
            manifest: json!({ "route": true }),
            js: START_ELT_JS,
        },
        FunctionSpec {
            name: "keep-secret",
            manifest: json!({ "route": true, "secrets": { "write": true } }),
            js: KEEP_SECRET_JS,
        },
    ]
}

/// The catalog app, published with [`functions`] in the Local org and listed,
/// and a published install of it in a second org whose guest is its Owner.
struct Installed {
    publisher: Tenant,
    installer: Tenant,
    catalog_app_id: Uuid,
    install_id: Uuid,
}

async fn installed() -> Installed {
    let publisher = seeded_tenant().await;
    let catalog_app_id = publish_app(&publisher, CATALOG_APP, demo_workspace_id(), &functions())
        .await
        .app_id;
    let installer = throwaway_org(&publisher).await;
    // A function runs in its workspace's context, so the install's is a
    // compiled one of the installing org's.
    let root = write_config("  - name: duck\n    type: duckdb\n    path: install.duckdb\n");
    let workspace = compile(&installer, root.path()).await;
    std::mem::forget(root);
    let staff = seed_global_owner(&installer.db).await;
    list(&staff, catalog_app_id).await.expect("list");
    let install_id = install(&staff, catalog_app_id, installer.org_id, workspace, INSTALL)
        .await
        .expect("install");
    publish_install(&installer.db, install_id).await;
    Installed {
        publisher,
        installer,
        catalog_app_id,
        install_id,
    }
}

#[tokio::test]
async fn an_install_answers_calls_to_its_catalog_apps_functions() {
    let Installed {
        installer,
        catalog_app_id,
        install_id,
        ..
    } = installed().await;

    let call = call_function_in(&installer.org_slug, INSTALL, "whoami", json!({})).await;
    assert_eq!(call.status, StatusCode::OK, "stream: {}", call.raw);
    assert_eq!(
        call.frame("data"),
        Some(&json!({ "caller": installer.guest_id.to_string() })),
        "stream: {}",
        call.raw
    );

    // The run is the install's, against the catalog app's build.
    let production = oxy_api_custom_apps::custom_apps_environments::fixed_pointers(
        &installer.db,
        catalog_app_id,
    )
    .await
    .expect("pointers")
    .production
    .expect("the catalog app is promoted");
    let rows = invocations(&installer.db, install_id, "whoami").await;
    assert_eq!(rows.len(), 1, "the install records its own invocation");
    assert_eq!(rows[0].status, "success");
    assert_eq!(rows[0].build_id, production);
    assert!(
        invocations(&installer.db, catalog_app_id, "whoami")
            .await
            .is_empty(),
        "an install's run is not recorded against the catalog app"
    );
}

#[tokio::test]
async fn an_installs_function_that_needs_an_approved_power_is_refused() {
    let Installed {
        publisher,
        installer,
        install_id,
        ..
    } = installed().await;

    let call = call_function_in(&installer.org_slug, INSTALL, "keep-secret", json!({})).await;
    assert_eq!(call.status, StatusCode::CONFLICT, "body: {}", call.raw);
    let body: serde_json::Value = serde_json::from_str(&call.raw).expect("a JSON refusal");
    assert_eq!(body["error"], "catalog_install", "body: {body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("`secrets`"),
        "the refusal names the power: {body}"
    );
    assert!(
        invocations(&installer.db, install_id, "keep-secret")
            .await
            .is_empty(),
        "a refused call leaves no invocation"
    );

    // The catalog app itself still runs it in its own org.
    let own = call_function_in(&publisher.org_slug, CATALOG_APP, "keep-secret", json!({})).await;
    assert_ne!(own.status, StatusCode::CONFLICT, "body: {}", own.raw);
}

/// An install's function cannot start production ELT in the installing org:
/// `ctx.airway.run` is refused when it is called.
#[tokio::test]
async fn an_installs_function_cannot_start_an_airway_run() {
    let Installed {
        publisher,
        installer,
        ..
    } = installed().await;

    const REFUSED: &str = "ctx.airway.run is not available to an installed catalog app";
    let call = call_function_in(&installer.org_slug, INSTALL, "start-elt", json!({})).await;
    let error = call
        .frame("error")
        .unwrap_or_else(|| panic!("the run must end in an error: {}", call.raw));
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains(REFUSED),
        "stream: {}",
        call.raw
    );

    // In its own org the catalog app's call is not refused as an install's.
    let own = call_function_in(&publisher.org_slug, CATALOG_APP, "start-elt", json!({})).await;
    assert!(!own.raw.contains(REFUSED), "stream: {}", own.raw);
}
