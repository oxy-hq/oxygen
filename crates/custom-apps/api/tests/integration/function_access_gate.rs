//! A function's `access`, and a sandbox's `x-oxy-fn-as-role: member`, through
//! the real route, isolate and invocation rows.
//!
//! - `access: "admin"` admits an app admin (the guest Owner here) and refuses
//!   a member before anything runs: `403 FunctionAccessDenied`, no invocation row.
//!   Publish does not accept the field yet, so the test writes it onto the
//!   stored entry, which is what the gate reads (`gate_roster`).
//! - A `dev-<handle>` sandbox honours the header and only ever lowers: the
//!   function's `ctx.user.appRole` and the gate both see `member`; the user's
//!   identity is unchanged. `production` refuses the header, and `admin` is not
//!   a value.
//! - A function with no `access` is untouched.

use axum::http::StatusCode;
use entity::app_builds;
use oxy_api_custom_apps::custom_apps_environments::{self, EnvAction};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde_json::json;

use crate::common::demo_workspace_id;
use crate::custom_app_functions_fixture::{
    BUILD_ID, FnCall, FunctionSpec, ORG_SLUG, Tenant, call_function_with, invocations, publish_app,
    seeded_tenant,
};

const APP: &str = "fn-access";
const SANDBOX: &str = "dev-luong";

const WHO_JS: &str = r#"
export default async (req, ctx) =>
  Response.json({ appRole: ctx.user.appRole, id: ctx.user.id, positions: ctx.user.positions });
"#;

fn functions() -> Vec<FunctionSpec> {
    vec![
        FunctionSpec {
            name: "roster",
            // Published without `access`: publish does not accept it yet
            // (`function_access::PUBLISH_ACCEPTS`). `gate_roster` writes it
            // onto the stored entry, which is what the gate reads.
            manifest: json!({ "route": true }),
            js: WHO_JS,
        },
        FunctionSpec {
            name: "open",
            manifest: json!({ "route": true }),
            js: WHO_JS,
        },
    ]
}

/// The app published and promoted, with a sandbox serving production's build,
/// and the guest made staff (a sandbox is staff's).
async fn app_with_sandbox() -> (Tenant, uuid::Uuid) {
    let t = seeded_tenant().await;
    let published = publish_app(&t, APP, demo_workspace_id(), &functions()).await;
    gate_roster(&t, published.app_id).await;
    let build = app_builds::Entity::find()
        .filter(app_builds::Column::AppId.eq(published.app_id))
        .filter(app_builds::Column::BuildId.eq(BUILD_ID))
        .one(&t.db)
        .await
        .expect("read builds")
        .expect("the published build")
        .id;
    crate::app_environments::seed_sandbox(&t.db, published.app_id, SANDBOX, t.guest_id).await;
    custom_apps_environments::record_move(
        &t.db,
        published.app_id,
        &AppEnvironment::parse(SANDBOX).expect("a sandbox name"),
        Some(build),
        EnvAction::Publish,
        Some(t.guest_id),
    )
    .await
    .expect("point the sandbox");
    crate::app_environments_phase_1b::make_guest_staff();
    (t, published.app_id)
}

/// `"access": "admin"` on `roster`'s stored manifest entry, before any call
/// reads the row.
async fn gate_roster(t: &Tenant, app_id: uuid::Uuid) {
    use sea_orm::sea_query::Expr;
    let updated = entity::app_functions::Entity::update_many()
        .col_expr(
            entity::app_functions::Column::ManifestJson,
            Expr::value(json!({ "route": true, "access": "admin" })),
        )
        .filter(entity::app_functions::Column::AppId.eq(app_id))
        .filter(entity::app_functions::Column::Name.eq("roster"))
        .exec(&t.db)
        .await
        .expect("gate roster");
    assert_eq!(updated.rows_affected, 1, "one stored entry for roster");
}

async fn call(name: &str, headers: &[(&str, &str)]) -> FnCall {
    let mut all = vec![("authorization", "Bearer t")];
    all.extend_from_slice(headers);
    call_function_with(ORG_SLUG, APP, name, json!({}), &all).await
}

#[tokio::test]
async fn an_admin_passes_the_gate_and_sees_admin() {
    let (t, app_id) = app_with_sandbox().await;
    let ok = call("roster", &[]).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.raw);
    assert_eq!(ok.frame("data").unwrap()["appRole"], "admin");
    assert_eq!(invocations(&t.db, app_id, "roster").await.len(), 1);
}

#[tokio::test]
async fn a_sandbox_member_is_refused_by_the_gate_before_anything_runs() {
    let (t, app_id) = app_with_sandbox().await;
    let refused = call(
        "roster",
        &[("x-oxy-app-env", SANDBOX), ("x-oxy-fn-as-role", "member")],
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.raw);
    assert!(
        refused.raw.contains("FunctionAccessDenied"),
        "{}",
        refused.raw
    );
    assert!(invocations(&t.db, app_id, "roster").await.is_empty());
}

/// The same sandbox call without the header is the admin's; with it, the
/// ungated function sees `member` and the user's own id.
#[tokio::test]
async fn the_header_lowers_app_role_and_keeps_the_user() {
    let (_t, _app) = app_with_sandbox().await;
    let sandbox = ("x-oxy-app-env", SANDBOX);
    let admin = call("open", &[sandbox]).await;
    assert_eq!(admin.status, StatusCode::OK, "{}", admin.raw);
    let lowered = call("open", &[sandbox, ("x-oxy-fn-as-role", "member")]).await;
    assert_eq!(lowered.status, StatusCode::OK, "{}", lowered.raw);
    let (a, l) = (admin.frame("data").unwrap(), lowered.frame("data").unwrap());
    assert_eq!(a["appRole"], "admin");
    assert_eq!(l["appRole"], "member");
    assert_eq!(a["id"], l["id"], "who the user is never changes");
    assert_eq!(l["positions"], json!([]));
}

#[tokio::test]
async fn production_refuses_the_header_and_runs_nothing() {
    let (t, app_id) = app_with_sandbox().await;
    let refused = call("open", &[("x-oxy-fn-as-role", "member")]).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.raw);
    assert!(refused.raw.contains("AsRoleNotAllowed"), "{}", refused.raw);
    assert!(invocations(&t.db, app_id, "open").await.is_empty());
}

#[tokio::test]
async fn the_header_never_raises() {
    let (t, app_id) = app_with_sandbox().await;
    for value in ["admin", "owner", ""] {
        let refused = call(
            "open",
            &[("x-oxy-app-env", SANDBOX), ("x-oxy-fn-as-role", value)],
        )
        .await;
        assert_eq!(
            refused.status,
            StatusCode::BAD_REQUEST,
            "{value:?} {}",
            refused.raw
        );
        assert!(refused.raw.contains("AsRoleInvalid"), "{}", refused.raw);
    }
    assert!(invocations(&t.db, app_id, "open").await.is_empty());
}
