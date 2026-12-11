//! Shared fixture for the `custom_app_functions_*` modules — no tests of its own.
//!
//! It publishes an app that declares Oxy Functions and calls them the way a
//! browser does. Each piece is the production one:
//!
//! - **Tenant.** `oxy dev seed`'s rows (`seed_demo`) in a per-test database with
//!   every migrator applied (`Schema::All`: a manual run writes `agentic_runs`
//!   and `agentic_task_queue`). The Local org's guest is made its **Owner** —
//!   publish admits an org Admin or above, and a system run (manual, schedule)
//!   executes as the org owner and fails when the org has none. A test whose
//!   side effects key on the org id takes an org of its own from
//!   [`throwaway_org`] instead of the Local org's fixed id.
//! - **Bundle.** An in-memory tar.gz of `index.html`, `oxy-app.json` and one
//!   `functions/<name>.js` per declared function: the layout `oxyc publish`
//!   uploads (`sdk/cli/src/publish/functions.ts` bundles each function to that
//!   path as ESM), and the key the runtime reads before calling the module's
//!   `export default async (req, ctx)`.
//! - **Publish.** The real `publish()` with `promote: true`, into the filesystem
//!   build store (`test_db` unsets `OXY_CUSTOMER_APPS_S3_BUCKET`).
//! - **Route.** `/customer-apps/{*path}` → `serve_dispatch` with the required
//!   `ServeState` `custom_apps_seams::outer` gives it: the data-plane query
//!   executor, and here no preagg cache (`PreaggCacheCtx::default()`, as on a
//!   node without a rebuild worker). Its layers (32 MiB body limit, compression,
//!   `record_error_body`) are left off: these calls send small bodies and no
//!   `Accept-Encoding`. A function answers
//!   `POST /customer-apps/<org>/<app>/fn/<name>` with an SSE stream. This is a
//!   copy of production, and `custom_app_functions_manual_run_guards` pins both
//!   sides: the layers and state `outer` gives that route, and the state kept here.
//! - **Identity.** `BuiltInAuthenticator` falls back to the guest when no auth
//!   method is configured, and `user_can_access_app` decides from its membership
//!   — the path `example_app_serving` takes.

use std::sync::Arc;

use crate::publishing::publish;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::any;
use chrono::Utc;
use entity::prelude::{AppFunctionInvocations, Organizations};
use entity::{app_function_invocations, org_members, org_members::OrgRole, organizations};
use oxy_server::custom_apps_functions_door::custom_apps_functions::seam::FunctionQueryExecutor;
use oxy_server::custom_apps_publish_door::custom_apps_publish::{
    OrgRef, PublishInput, PublishResult,
};
// The demo seed with the example apps, `oxy-server`'s since decompose SD.
// The serve surface, through `oxy-server`'s door (custom-apps split C7-prep).
use oxy_authn::user::{LOCAL_GUEST_EMAIL, UserService};
use oxy_authz::Identity;
use oxy_server::custom_apps_serve_door::serve as custom_apps_serve;
use oxy_server::dev::seed::fixture as seed;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

use crate::common::{Schema, examples_path, test_db_with};

/// The org `seed_demo` creates, which every app here is published into.
pub(crate) const ORG_SLUG: &str = "local";
/// Each app is published once, so one build id serves them all.
pub(crate) const BUILD_ID: &str = "fn-e2e-1";

const INDEX_HTML: &[u8] =
    b"<!doctype html><html><head><title>fn e2e</title></head><body></body></html>";

/// The seeded database, an org (the Local org, or one from [`throwaway_org`]),
/// and its guest Owner.
pub(crate) struct Tenant {
    pub(crate) db: DatabaseConnection,
    pub(crate) org_id: Uuid,
    /// The `<org>` in `/customer-apps/<org>/<app>/…`.
    pub(crate) org_slug: String,
    pub(crate) guest_id: Uuid,
}

impl Tenant {
    /// The guest Owner as a request's actor — a browser session, no key or
    /// token — which is what a handler hands the sandbox ops.
    pub(crate) fn guest(&self) -> oxy_surface_core::audit::RequestActor {
        oxy_surface_core::audit::RequestActor::session(oxy_authz::AuthenticatedUser {
            id: self.guest_id,
            email: Some(LOCAL_GUEST_EMAIL.to_string()),
            name: "Guest".to_string(),
            picture: None,
            status: oxy_authz::UserStatus::Active,
            credential: None,
        })
    }
}

/// One declared function: its `oxy-app.json` entry and its bundled module.
pub(crate) struct FunctionSpec {
    pub(crate) name: &'static str,
    pub(crate) manifest: Value,
    pub(crate) js: &'static str,
}

pub(crate) async fn seeded_tenant() -> Tenant {
    let db = test_db_with(Schema::All).await;
    seed::seed_demo(Some(examples_path()))
        .await
        .expect("seed_demo");
    // The seed gives the Local org its demo workspace, and the fixtures built on
    // this tenant then add one of their own — two in one org, which
    // `uq_workspaces_org_id` refuses. Nothing here is about the org's workspace
    // count, so this database does without the rule (the drop reaches no other
    // test; see `allow_several_workspaces_per_org`).
    crate::common::allow_several_workspaces_per_org(&db).await;
    let org_id = Organizations::find()
        .filter(organizations::Column::Slug.eq(ORG_SLUG))
        .one(&db)
        .await
        .expect("query org")
        .expect("seed_demo creates the local org")
        .id;
    let guest_id = add_guest_as_owner(&db, org_id).await;
    Tenant {
        db,
        org_id,
        org_slug: ORG_SLUG.to_string(),
        guest_id,
    }
}

/// A fresh org in `t`'s database with the guest as its Owner, for a test whose
/// side effects key on the org id. The OLTP zoo provisions and then drops the
/// org's tenant database on the cluster `OXY_DATABASE_URL` names; keyed on the
/// Local org's fixed id, that would take a dev box's real tenant with it.
pub(crate) async fn throwaway_org(t: &Tenant) -> Tenant {
    let id = Uuid::new_v4();
    let slug = format!("fn-e2e-{}", &id.simple().to_string()[..8]);
    organizations::ActiveModel {
        id: ActiveValue::Set(id),
        name: ActiveValue::Set(slug.clone()),
        slug: ActiveValue::Set(slug.clone()),
        ..Default::default()
    }
    .insert(&t.db)
    .await
    .expect("seed a throwaway org");
    let guest_id = add_guest_as_owner(&t.db, id).await;
    Tenant {
        db: t.db.clone(),
        org_id: id,
        org_slug: slug,
        guest_id,
    }
}

async fn add_guest_as_owner(db: &DatabaseConnection, org_id: Uuid) -> Uuid {
    let guest = UserService::get_or_create_user(
        oxy_platform::db::establish_connection,
        &Identity {
            // A fixture that must MINT its guest, so no id.
            user_id: None,
            email: LOCAL_GUEST_EMAIL.to_string(),
            name: Some("Local User".to_string()),
            picture: None,
        },
    )
    .await
    .expect("guest user");
    let now = Utc::now().fixed_offset();
    org_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_id: ActiveValue::Set(org_id),
        user_id: ActiveValue::Set(guest.id),
        role: ActiveValue::Set(OrgRole::Owner),
        created_at: ActiveValue::Set(now),
        updated_at: ActiveValue::Set(now),
    }
    .insert(db)
    .await
    .expect("guest owner membership");
    guest.id
}

/// The tar.gz `oxyc publish` would upload for an app declaring `functions`.
pub(crate) fn bundle(slug: &str, functions: &[FunctionSpec]) -> Vec<u8> {
    let declared: serde_json::Map<String, Value> = functions
        .iter()
        .map(|f| (f.name.to_string(), f.manifest.clone()))
        .collect();
    let manifest =
        serde_json::json!({ "schemaVersion": 2, "slug": slug, "functions": declared }).to_string();
    let artifacts: Vec<(String, &[u8])> = functions
        .iter()
        .map(|f| (format!("functions/{}.js", f.name), f.js.as_bytes()))
        .collect();
    let mut files: Vec<(&str, &[u8])> = vec![
        ("index.html", INDEX_HTML),
        ("oxy-app.json", manifest.as_bytes()),
    ];
    files.extend(artifacts.iter().map(|(path, js)| (path.as_str(), *js)));
    tar_gz(&files)
}

/// Publishes `functions` as app `slug` in `workspace`, promoted, as the guest.
pub(crate) async fn publish_app(
    t: &Tenant,
    slug: &str,
    workspace: Uuid,
    functions: &[FunctionSpec],
) -> PublishResult {
    publish(PublishInput {
        org_ref: Some(OrgRef::Id(t.org_id)),
        app_slug: slug.to_string(),
        project_id: workspace,
        branch: None,
        build_id: BUILD_ID.to_string(),
        name: None,
        promote: true,
        tarball: bundle(slug, functions),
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
    .expect("a bundle carrying every declared function publishes and promotes")
}

/// Production's own value for `key` in app `app_id` of `workspace`. A build
/// declaring `key` required — a webhook's `secretVar` is, by construction —
/// cannot be promoted, by a promoting publish or `oxyc promote`, until
/// production holds one (`custom_apps_publish::production_gate`); a test
/// whose production serves such a build sets it first, as an operator would.
pub(crate) async fn set_production_secret(
    t: &Tenant,
    workspace: Uuid,
    app_id: Uuid,
    key: &str,
    value: &str,
) {
    let secrets = oxy_platform::secrets::secret_manager::SecretManagerService::new(workspace);
    secrets
        .set_app_secret_in(&t.db, app_id, None, key, value, t.guest_id)
        .await
        .unwrap_or_else(|e| panic!("set production's {key}: {e}"));
    secrets.clear_cache().await;
}

/// Staging's build made live by the promote `oxyc promote` sends, as the
/// guest: the path for a build whose required keys production holds only once
/// the app exists.
pub(crate) async fn promote_staging(t: &Tenant, app_id: Uuid) {
    use oxy_server::custom_apps_publish_door::custom_apps_promote::{act, resolve::PromoteRequest};
    let request = PromoteRequest {
        from: "staging".to_string(),
        ..Default::default()
    };
    act::promote(
        (&t.db, &crate::publisher()),
        &t.guest(),
        app_id,
        "production",
        &request,
    )
    .await
    .expect("staging's build is promoted to production");
}

/// Publishes `functions` as build `build_id` of app `slug`, promoted (to
/// production and staging) or not (staging only) — two calls give an app a
/// production build and a different staging build.
pub(crate) async fn publish_build(
    t: &Tenant,
    slug: &str,
    workspace: Uuid,
    build_id: &str,
    promote: bool,
    functions: &[FunctionSpec],
) -> PublishResult {
    publish(PublishInput {
        org_ref: Some(OrgRef::Id(t.org_id)),
        app_slug: slug.to_string(),
        project_id: workspace,
        branch: None,
        build_id: build_id.to_string(),
        name: None,
        promote,
        tarball: bundle(slug, functions),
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
    .expect("the bundle publishes")
}

/// The custom-app serve route with the state `custom_apps_seams::outer` gives
/// it: the data-plane query executor, and no preagg cache.
pub(crate) fn serve_router() -> Router {
    Router::new()
        .route(
            "/customer-apps/{*path}",
            any(custom_apps_serve::serve_dispatch),
        )
        .with_state(crate::serve_state())
}

/// One function call's response: its status and headers, and its SSE frames as
/// `(event, data)` alongside the raw stream for failure messages.
pub(crate) struct FnCall {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) frames: Vec<(String, Value)>,
    pub(crate) raw: String,
}

impl FnCall {
    /// The `data` of the first frame named `event`.
    pub(crate) fn frame(&self, event: &str) -> Option<&Value> {
        self.frames
            .iter()
            .find(|(name, _)| name == event)
            .map(|(_, data)| data)
    }
}

/// `POST /customer-apps/local/<app>/fn/<name>` with `body`, as the guest.
pub(crate) async fn call_function(app_slug: &str, name: &str, body: Value) -> FnCall {
    call_function_in(ORG_SLUG, app_slug, name, body).await
}

/// [`call_function`] for an app published in the org `org_slug`.
pub(crate) async fn call_function_in(
    org_slug: &str,
    app_slug: &str,
    name: &str,
    body: Value,
) -> FnCall {
    call_function_with(org_slug, app_slug, name, body, &[]).await
}

/// [`call_function_in`] with extra request headers (an `Idempotency-Key`, a
/// `Host`, an `Origin`).
pub(crate) async fn call_function_with(
    org_slug: &str,
    app_slug: &str,
    name: &str,
    body: Value,
    headers: &[(&str, &str)],
) -> FnCall {
    let mut request = Request::builder()
        .method("POST")
        .uri(format!("/customer-apps/{org_slug}/{app_slug}/fn/{name}"))
        .header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::from(body.to_string())).expect("request");
    let response = serve_router().oneshot(request).await.expect("oneshot");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("read body");
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    FnCall {
        status,
        headers,
        frames: parse_sse(&raw),
        raw,
    }
}

fn parse_sse(raw: &str) -> Vec<(String, Value)> {
    raw.split("\n\n")
        .filter_map(|frame| {
            let event = frame.lines().find_map(|l| l.strip_prefix("event: "))?;
            let data = frame.lines().find_map(|l| l.strip_prefix("data: "))?;
            Some((event.to_string(), serde_json::from_str(data).ok()?))
        })
        .collect()
}

/// The invocation rows finalization wrote for one function, oldest first.
pub(crate) async fn invocations(
    db: &DatabaseConnection,
    app_id: Uuid,
    function_name: &str,
) -> Vec<app_function_invocations::Model> {
    AppFunctionInvocations::find()
        .filter(app_function_invocations::Column::AppId.eq(app_id))
        .filter(app_function_invocations::Column::FunctionName.eq(function_name))
        .order_by_asc(app_function_invocations::Column::CreatedAt)
        .all(db)
        .await
        .expect("query app_function_invocations")
}

/// The custom-app surface as `oxy-server`'s `surface_seams()` hands it to
/// `oxy-app`: the pod declarations of the `api` seam (the admin console and the
/// lists, behind the auth stack), the `workspace` seam (inside
/// `/{workspace_id}`) and the `public` seam (health, logs, errors, webhooks,
/// publish OIDC, debug, shell-context, outside it). The routers are not here:
/// since domain CA3 they are concrete over the surface's state, and
/// `api_router` builds them from its `AppState` through `oxy-server`'s state
/// seams, as it merges the agent piece's (`oxy-api-custom-apps-agent`) from
/// `driver_seams`. Each route is mounted once; handing them here as well makes
/// `api_router` panic on `Overlapping method route`.
///
/// The jobs, task kinds, outer mount and function runtime `serve` also requires
/// are not here: no test that routes a request through `oxy-app` reads them.
pub(crate) fn surface_seams() -> oxy_surface_core::seams::SurfaceSeams {
    use oxy_surface_core::seams::{SurfaceSeam, SurfaceSeams};
    SurfaceSeams {
        api: SurfaceSeam {
            routes: Router::new(),
            decls: oxy_api_custom_apps::route_roles().to_vec(),
        },
        workspace: SurfaceSeam {
            routes: Router::new(),
            decls: oxy_api_custom_apps::workspace_route_roles().to_vec(),
        },
        public: SurfaceSeam {
            routes: Router::new(),
            decls: oxy_api_custom_apps::public_route_roles()
                .iter()
                .chain(oxy_server::custom_apps_publish_public_route_roles())
                .chain(oxy_server::custom_apps_functions_door::public_route_roles())
                .copied()
                .collect(),
        },
        ..SurfaceSeams::empty()
    }
}

/// The flat `/api` tree `oxy-app` serves for every path outside
/// `/{workspace_id}/…`: the public routes, then the global ones behind the real
/// authentication, fences and guards. `flat_api_surface` merges no state seam,
/// so the surface's trees are built here, over its state (domain S1) as
/// `oxy-server`'s mount builds it, and lifted into the tree.
pub(crate) fn flat_api_router() -> Router {
    let app_state = oxy_server::router::bare_app_state();
    let state = oxy_server::custom_apps_state(&app_state);
    oxy_server::router::flat_api_surface(
        oxy_api_custom_apps::routes(
            state.clone(),
            oxy_server::custom_apps_build_check_routes(),
            oxy_server::custom_apps_environment_routes(&app_state),
            oxy_server::custom_apps_publish_routes(state.publisher.clone()),
            oxy_server::custom_apps_console_routes(),
        )
        .with_state(()),
        // The agent piece's data plane, ask and automation run, built by
        // `oxy-server`'s own door over detached driver ports and the same bare
        // state `flat_api_surface` applies (no test here starts an ask).
        oxy_api_custom_apps::public_routes(state.clone())
            .with_state(())
            .merge(oxy_server::custom_apps_publish_public_routes().with_state(()))
            // The provider webhooks (`oxy-api-custom-apps-functions`, custom-apps
            // split C8), as `custom_apps_seams::custom_apps_public_routes` merges them.
            .merge(
                oxy_server::custom_apps_functions_door::public_routes(
                    oxy_server::custom_apps_function_runs(),
                )
                .with_state(()),
            )
            // The serve surface's health and custom-domain handoff (custom-apps
            // split C7), as `custom_apps_seams::custom_apps_public_routes` merges them.
            .merge(
                custom_apps_serve::public_routes(oxy_server::custom_apps_serve_public_state(
                    &oxy_server::router::bare_app_state(),
                ))
                .with_state(()),
            )
            .merge(
                oxy_server::driver_seams::custom_apps_agent_routes(
                    &agentic_pipeline::drivers::PipelineDrivers::detached(),
                    &oxy_server::router::bare_app_state(),
                )
                .with_state(()),
            ),
        oxy_api_custom_apps::admin_sections(state),
        Vec::new(),
    )
}

/// An in-memory tar.gz of `files`, the bundle layout `oxyc publish` uploads.
/// Also `custom_apps_publish_function_artifacts::tar_gz`.
pub(crate) fn tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    for (path, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, path, *bytes)
            .expect("append file");
    }
    builder
        .into_inner()
        .expect("finish tar")
        .finish()
        .expect("finish gzip")
}

/// The serve route's required state as the tests mount it: no preagg cache
/// (no rebuild worker runs here), production's relay to the Factory, and
/// production's function host over the data-plane executor below and
/// production's usage sink.
pub(crate) fn serve_state() -> custom_apps_serve::ServeState {
    custom_apps_serve::ServeState::new(custom_apps_serve::ServeParts {
        preagg: oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx::default(),
        compile: oxy_compile_runtime::reconcile::enqueue::compile_host(std::sync::Arc::new(
            agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
        )),
        revisions: oxy_compile_runtime::compiled_revisions(),
        relay: function_relay(),
        invoker: function_invoker(query_executor()),
        usage_counter: oxy_server::custom_apps_usage_counter(),
    })
}

/// Production's function host (custom-apps split B5: `oxy-server`'s
/// `HostFunctionInvoker`), over `query_exec` and production's usage sink.
pub(crate) fn function_invoker(
    query_exec: std::sync::Arc<dyn oxy_surface_core::function_seam::FunctionQueryExecutor>,
) -> std::sync::Arc<dyn custom_apps_serve::function_request::FunctionInvoker> {
    std::sync::Arc::new(oxy_server::function_invoker::HostFunctionInvoker::new(
        query_exec,
        host_ports(),
    ))
}

/// The ports every function host carries, as production builds them
/// (`oxy-server`'s `custom_apps_host_ports()`): the usage sink, app events,
/// the sandbox branch homes, notifications and the registered sandbox companies.
pub(crate) fn host_ports()
-> oxy_server::custom_apps_functions_door::custom_apps_functions::host::HostPorts {
    oxy_server::custom_apps_host_ports()
}

/// Production's relay to the Factory (domain S2-j: `oxy-server`'s
/// `IdeProxyFunctionRelay` over its `ide_proxy`), so a test invocation is
/// placed exactly as production places it. A test that sets
/// `OXY_IDE_UPSTREAM` (`custom_app_functions_forwarded`) drives the real hop.
pub(crate) fn function_relay()
-> std::sync::Arc<dyn custom_apps_serve::function_relay::FunctionRelay> {
    oxy_server::custom_apps_function_relay()
}

/// Production's sandbox token audit (`oxy-server`'s
/// `custom_apps_sandbox_token_audit()`, custom-apps split C6-prep), which the
/// sandboxes' maintenance sweep records an ended token's event through.
pub(crate) fn token_audit() -> &'static dyn oxy_custom_apps::sandbox_token_audit::SandboxTokenAudit
{
    static AUDIT: std::sync::LazyLock<
        std::sync::Arc<dyn oxy_custom_apps::sandbox_token_audit::SandboxTokenAudit>,
    > = std::sync::LazyLock::new(oxy_server::custom_apps_sandbox_token_audit);
    &**AUDIT
}

/// Production's custom-app usage sink (domain CA8), which in a test process,
/// with no token broker, reaches no Airhouse: usage reads answer from Postgres,
/// as they did before the sink was a required argument.
pub(crate) fn usage_sink() -> std::sync::Arc<dyn oxy_custom_apps::usage_airhouse::UsageSink> {
    std::sync::Arc::new(
        oxy_api_custom_apps::usage::airhouse_usage_sink::AirhouseUsageSink::default(),
    )
}

/// The data-plane query executor the functions tests mount, over a test host
/// that drives no compiles (depth E3: the executor takes its host as a field)
/// and detached driver ports (depth agentic-4 B4b): no test that mounts it
/// seeds an Airway run through `ctx.airway` (the staging-pin case that does
/// builds its own host over its database, `custom_app_staging_pin/airway_host`).
pub(crate) fn query_executor()
-> std::sync::Arc<dyn oxy_surface_core::function_seam::FunctionQueryExecutor> {
    std::sync::Arc::new(
        oxy_server::surface_contexts::custom_apps::DataPlaneQueryExecutor::new(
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
            ),
            agentic_pipeline::drivers::PipelineDrivers::detached().airway,
        ),
    )
}
