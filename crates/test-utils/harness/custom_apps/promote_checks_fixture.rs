//! What the promote checks' cases (`oxy-server`'s group since domain CA3:
//! `app_checker`, `build_checks`, `promote_checks_production`) take from this
//! group's other cases: a sandbox publish's bundle and input, a person's
//! promote and rollback, the two-environment app, the promote checks gate on
//! for one org. Holds no tests, so both groups `#[path]`-include it; the
//! modules these lived in (`sandbox_publish`, `promote_rollback`,
//! `app_environments_phase_1b`, `promote_checks_gate`, `oltp_changes_fixture`)
//! re-export them at their old paths.

use crate::publishing::publish;
use axum::http::StatusCode;
use chrono::Utc;
use entity::{app_builds, apps, audit_events, feature_flag};
use oxy_authn::user::LOCAL_GUEST_EMAIL;
use oxy_server::custom_apps_publish_door::custom_apps_publish::{OrgRef, PublishInput};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::common::demo_workspace_id;
use crate::custom_app_functions_fixture::{FunctionSpec, Tenant, publish_app, tar_gz};
use crate::sandbox_agent_token::fixture::{Agent, send};

// ── a sandbox publish (`sandbox_publish`) ────────────────────────────────────

const INDEX_HTML: &[u8] =
    b"<!doctype html><html><head><title>sandbox</title></head><body></body></html>";

pub(crate) fn sandbox(handle: &str) -> AppEnvironment {
    AppEnvironment::Dev {
        handle: handle.into(),
    }
}

/// A bundle of `functions`, with `extra` merged into its `oxy-app.json` and
/// `files` beside it.
pub(crate) fn bundle(
    slug: &str,
    functions: &[FunctionSpec],
    extra: Value,
    files: &[(&str, &[u8])],
) -> Vec<u8> {
    let declared: serde_json::Map<String, Value> = functions
        .iter()
        .map(|f| (f.name.to_string(), f.manifest.clone()))
        .collect();
    let mut manifest = json!({ "schemaVersion": 2, "slug": slug, "functions": declared });
    if let (Some(manifest), Some(extra)) = (manifest.as_object_mut(), extra.as_object()) {
        manifest.extend(extra.clone());
    }
    let manifest = manifest.to_string();
    let artifacts: Vec<(String, &[u8])> = functions
        .iter()
        .map(|f| (format!("functions/{}.js", f.name), f.js.as_bytes()))
        .collect();
    let mut all: Vec<(&str, &[u8])> = vec![
        ("index.html", INDEX_HTML),
        ("oxy-app.json", manifest.as_bytes()),
    ];
    all.extend(artifacts.iter().map(|(path, js)| (path.as_str(), *js)));
    all.extend_from_slice(files);
    tar_gz(&all)
}

/// A draft publish of `tarball` as `build_id`, by the guest.
pub(crate) fn input(t: &Tenant, slug: &str, build_id: &str, tarball: Vec<u8>) -> PublishInput {
    PublishInput {
        org_ref: Some(OrgRef::Id(t.org_id)),
        app_slug: slug.to_string(),
        project_id: demo_workspace_id(),
        branch: None,
        build_id: build_id.to_string(),
        name: None,
        promote: false,
        tarball,
        manifest: None,
        source_repo: None,
        commit_sha: None,
        published_by: Some(t.guest_id),
        published_by_email: Some(LOCAL_GUEST_EMAIL.to_string()),
        publisher: Some(oxy_access::Caller::without_credential(
            t.guest_id,
            LOCAL_GUEST_EMAIL,
        )),
        machine_app_id: None,
        published_via: None,
        semantic_revision_id: None,
        confirm_schedule_removals: Vec::new(),
        sdk_version: None,
    }
}

pub(crate) async fn app_row(db: &DatabaseConnection, id: Uuid) -> apps::Model {
    apps::Entity::find_by_id(id)
        .one(db)
        .await
        .expect("read the app")
        .expect("the app")
}

pub(crate) async fn build_pk(db: &DatabaseConnection, app: Uuid, build_id: &str) -> Option<Uuid> {
    app_builds::Entity::find()
        .filter(app_builds::Column::AppId.eq(app))
        .filter(app_builds::Column::BuildId.eq(build_id))
        .one(db)
        .await
        .expect("read the build")
        .map(|build| build.id)
}

// ── a person's promote and rollback (`promote_rollback`) ─────────────────────

/// One request to `/api` in the minter's own browser session: a staff person.
pub(crate) async fn person(
    agent: &Agent,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    send(method, uri, &[("cookie", &agent.cookie)], body).await
}

/// `POST …/environments/{to}/promote` with `body`.
pub(crate) async fn promote(agent: &Agent, to: &str, body: Value) -> (StatusCode, Value) {
    let uri = format!("/customer-apps/{}/environments/{to}/promote", agent.app.id);
    person(agent, "POST", &uri, Some(body)).await
}

/// `POST …/environments/{environment}/rollback` with `body`.
pub(crate) async fn rollback(agent: &Agent, environment: &str, body: Value) -> (StatusCode, Value) {
    let uri = format!(
        "/customer-apps/{}/environments/{environment}/rollback",
        agent.app.id
    );
    person(agent, "POST", &uri, Some(body)).await
}

/// `(production, staging)` as the environment rows hold them now.
pub(crate) async fn pointers(agent: &Agent) -> (Option<Uuid>, Option<Uuid>) {
    let serving =
        oxy_api_custom_apps::custom_apps_environments::fixed_pointers(&agent.t.db, agent.app.id)
            .await
            .expect("read the environments");
    (serving.production, serving.staging)
}

/// The app's audit rows with `action`, oldest first.
pub(crate) async fn audit_rows(agent: &Agent, action: &str) -> Vec<audit_events::Model> {
    audit_events::Entity::find()
        .filter(audit_events::Column::Action.eq(action))
        .filter(audit_events::Column::OrgId.eq(agent.app.org_id))
        .order_by_asc(audit_events::Column::Seq)
        .all(&agent.t.db)
        .await
        .expect("read the audit rows")
}

/// The build the fixture's production serves (`agent-prod`) and staging's
/// (`agent-stg`).
pub(crate) async fn fixture_builds(agent: &Agent) -> (Uuid, Uuid) {
    let db = &agent.t.db;
    let prod = build_pk(db, agent.app.id, "agent-prod").await;
    let stg = build_pk(db, agent.app.id, "agent-stg").await;
    (prod.expect("agent-prod"), stg.expect("agent-stg"))
}

// ── the two-environment app (`app_environments_phase_1b`) ────────────────────

pub(crate) const APP: &str = "env-1b";
const STAGING_BUILD: &str = "env-1b-staging";

fn functions() -> Vec<FunctionSpec> {
    vec![FunctionSpec {
        name: "stamp",
        manifest: json!({ "route": true }),
        js: "export default async () => Response.json({ ran: true });",
    }]
}

/// The app with a promoted build (production) and a newer one published
/// without promote (staging). Returns (app_id, production build pk, staging
/// build pk).
pub(crate) async fn two_environments(t: &Tenant) -> (Uuid, Uuid, Uuid) {
    let app_id = publish_app(t, APP, demo_workspace_id(), &functions())
        .await
        .app_id;
    publish(PublishInput {
        org_ref: Some(OrgRef::Id(t.org_id)),
        app_slug: APP.to_string(),
        project_id: demo_workspace_id(),
        branch: None,
        build_id: STAGING_BUILD.to_string(),
        name: None,
        promote: false,
        tarball: crate::custom_app_functions_fixture::bundle(APP, &functions()),
        manifest: None,
        source_repo: None,
        commit_sha: None,
        published_by: Some(t.guest_id),
        published_by_email: Some(LOCAL_GUEST_EMAIL.to_string()),
        publisher: Some(oxy_access::Caller::without_credential(
            t.guest_id,
            LOCAL_GUEST_EMAIL,
        )),
        machine_app_id: None,
        published_via: None,
        semantic_revision_id: None,
        confirm_schedule_removals: Vec::new(),
        sdk_version: None,
    })
    .await
    .expect("an unpromoted publish lands in staging");
    let builds = app_builds::Entity::find()
        .filter(app_builds::Column::AppId.eq(app_id))
        .all(&t.db)
        .await
        .expect("read builds");
    let pk = |id: &str| {
        builds
            .iter()
            .find(|b| b.build_id == id)
            .unwrap_or_else(|| panic!("build {id}"))
            .id
    };
    (
        app_id,
        pk(crate::custom_app_functions_fixture::BUILD_ID),
        pk(STAGING_BUILD),
    )
}

// ── the promote checks gate on for one org (`promote_checks_gate`) ───────────

/// Turn `promote_checks_gate` on for the fixture's org alone, as a staff
/// member's org override does, and load the flag cache from the table.
pub(crate) async fn enable_gate(agent: &Agent) {
    let orgs: serde_json::Map<String, Value> = [(agent.app.org_id.to_string(), json!("on"))]
        .into_iter()
        .collect();
    feature_flag::ActiveModel {
        key: Set(oxy_feature_flags::PROMOTE_CHECKS_GATE.to_string()),
        // The registry default; the kill switch is in the document.
        enabled: Set(false),
        updated_at: Set(Utc::now().fixed_offset()),
        targeting: Set(Some(json!({
            "enabled": true,
            "orgs": orgs,
            "fallthrough": { "type": "variant", "variant": "off" },
        }))),
    }
    .insert(&agent.t.db)
    .await
    .expect("write the gate's org override");
    oxy_feature_flags::cache::load_once(flag_db(&agent.t.db))
        .await
        .expect("load the flag cache");
}

/// The flag cache's connector for a test: the test's own database handle, so a
/// load reads the override row the test just wrote, through the connection it
/// wrote it with (`OXY_DATABASE_URL` points at the same per-test database), not
/// the process-wide pool.
pub(crate) fn flag_db(
    db: &sea_orm::DatabaseConnection,
) -> impl oxy_feature_flags::ports::FlagDb + 'static {
    let db = db.clone();
    move || std::future::ready(Ok::<_, oxy_shared::errors::OxyError>(db.clone()))
}
