//! Shared fixture for a custom app's staging-host agent ask — no tests of its
//! own. Used by this group's `staging_agent_ask` (and, for Oxy staff and the
//! staging host, `staging_functions` and the modules that import them from
//! there), and by `oxy-server`'s `custom_app_ask_recovery`, which holds the
//! case that drives production's recovery resolver whole: a surface may not
//! depend on another, not even for tests (`internal-docs/domain-boundaries.md`
//! S3; depth E6, 5/5). Both `#[path]`-include it, so what it names under
//! `crate::` each group provides.

use std::path::Path as FsPath;
use std::sync::Arc;

use agentic_connector::write_hold::{HoldScope, scope_if};
use axum::http::{HeaderMap, HeaderValue};
use entity::{apps, audit_events};
use oxy_authn::user::LOCAL_GUEST_EMAIL;
use oxy_authz::AuthenticatedUser;
use oxy_workspace_runtime::custom_apps_gates::build_project_context;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde_json::Value;
use uuid::Uuid;

use crate::common::demo_workspace_id;
use crate::custom_app_functions_fixture::{Tenant, publish_build};

/// A file DuckDB in [`working_copy`]: a database the held platform builds a
/// connector for with no service behind it. The examples' databases are
/// Airhouse, which this suite does not run.
pub(crate) const DATABASE: &str = "scratch";

/// The host ports every resolver and context here is built with.
pub(crate) static HOST: std::sync::LazyLock<oxy_workspace_runtime::runtime_host::RuntimeHost> =
    std::sync::LazyLock::new(|| {
        oxy_workspace_runtime::runtime_host::RuntimeHost::new(
            oxy_workspace_runtime::runtime_host::RuntimeHostParts {
                compile: oxy_compile_runtime::reconcile::enqueue::compile_host(
                    std::sync::Arc::new(
                        agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
                    ),
                ),
                dispatcher: crate::no_compiles::factory(),
                monitoring: crate::no_monitoring::adapters(),
                revisions: oxy_compile_runtime::compiled_revisions(),
                pool_ceiling: oxy_surface_core::config::BootConfig::current()
                    .airhouse_pool
                    .ceiling(),
                workspace_opener: crate::workspace_ports::workspace_opener(),
                local_duckdb: crate::workspace_ports::local_duckdb(),
                feature_flags: crate::workspace_ports::feature_flags(),
                metric_usage: crate::workspace_ports::metric_usage(),
            },
        )
    });

/// A working copy declaring [`DATABASE`] over a directory of its own.
pub(crate) fn working_copy() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("working copy");
    std::fs::create_dir(root.path().join("data")).expect("data dir");
    std::fs::write(root.path().join("data/one.csv"), "x\n1\n").expect("data file");
    std::fs::write(
        root.path().join("config.yml"),
        format!(
            "databases:\n  - name: {DATABASE}\n    type: duckdb\n    dataset: data/\nmodels: []\n"
        ),
    )
    .expect("config.yml");
    root
}

pub(crate) fn guest(t: &Tenant) -> AuthenticatedUser {
    AuthenticatedUser {
        id: t.guest_id,
        email: Some(LOCAL_GUEST_EMAIL.to_string()),
        name: "Developer".to_string(),
        picture: None,
        credential: None,
        status: oxy_authz::UserStatus::Active,
    }
}

/// [`guest`] as the custom-app gate admits them: the row, with no credential
/// (a session), the user the ask's scope reads (domain CA5).
#[allow(dead_code)] // Each including group uses its own subset.
pub(crate) fn gate_guest(t: &Tenant) -> oxy_custom_apps::gate::GateUser {
    let user = guest(t);
    oxy_custom_apps::gate::GateUser::new(
        oxy_authz::UserRow {
            id: user.id,
            email: user.email,
            name: user.name,
            picture: user.picture,
            status: user.status,
        },
        None,
    )
}

pub(crate) fn on_host(host: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("host", HeaderValue::from_str(host).unwrap());
    h
}

/// An app published, promoted, from the demo workspace.
pub(crate) async fn app(t: &Tenant, slug: &str) -> Uuid {
    publish_build(t, slug, demo_workspace_id(), "ask-1", true, &[])
        .await
        .app_id
}

/// The platform `start_ask` builds, inside `hold` when there is one, over the
/// demo workspace's row with its working copy at `root`.
pub(crate) async fn platform(
    t: &Tenant,
    hold: Option<HoldScope>,
    root: &FsPath,
) -> Arc<OxyProjectContext> {
    let mut workspace = entity::workspaces::Entity::find_by_id(demo_workspace_id())
        .one(&t.db)
        .await
        .expect("query workspace")
        .expect("the demo workspace is seeded");
    workspace.path = Some(root.to_string_lossy().into_owned());
    let built = scope_if(
        hold,
        build_project_context(&workspace, t.guest_id, demo_workspace_id(), &HOST),
    )
    .await;
    Arc::new(built.unwrap_or_else(|r| panic!("context build failed: {}", r.status())))
}

/// Oxy staff: the Global Owner. Before any staging call of the test — the
/// non-production decision is cached per (user, app) for a minute.
pub(crate) fn make_guest_staff() {
    unsafe { std::env::set_var("OXY_OWNER", LOCAL_GUEST_EMAIL) };
}

pub(crate) fn staging_host(t: &Tenant, app: &str) -> String {
    format!("staging--{}--{app}.customer-apps.oxygen-hq.com", t.org_slug)
}

pub(crate) fn sandbox_host(t: &Tenant, app: &str, handle: &str) -> String {
    format!(
        "dev-{handle}--{}--{app}.customer-apps.oxygen-hq.com",
        t.org_slug
    )
}

/// The sandbox `dev-<handle>` of `app_id`, created the way the API creates it,
/// with `planes` stored on its row when given (any JSON, readable or not).
pub(crate) async fn create_sandbox(t: &Tenant, app_id: Uuid, handle: &str, planes: Option<Value>) {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

    let app = apps::Entity::find_by_id(app_id)
        .one(&t.db)
        .await
        .expect("query app")
        .expect("the app");
    let environment = oxy_surface_core::custom_app_environment::AppEnvironment::Dev {
        handle: handle.into(),
    };
    use oxy_server::custom_apps_environments_door::custom_apps_sandboxes::ops;
    let on = ops::OnQueue {
        db: &t.db,
        queue: &agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
    };
    ops::create(on, &app, &environment, &t.guest())
        .await
        .expect("create the sandbox");
    if let Some(planes) = planes {
        t.db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE app_environments SET planes = $3 WHERE app_id = $1 AND name = $2",
            [app_id.into(), environment.name().into(), planes.into()],
        ))
        .await
        .expect("store the planes");
    }
}

pub(crate) fn production_host(t: &Tenant, app: &str) -> String {
    format!("{}--{app}.customer-apps.oxygen-hq.com", t.org_slug)
}

/// Every `app.staging.held` row of the tenant's org.
pub(crate) async fn held_rows(t: &Tenant) -> Vec<audit_events::Model> {
    audit_events::Entity::find()
        .filter(audit_events::Column::Action.eq("app.staging.held"))
        .filter(audit_events::Column::OrgId.eq(t.org_id))
        .all(&t.db)
        .await
        .expect("query audit_events")
}
