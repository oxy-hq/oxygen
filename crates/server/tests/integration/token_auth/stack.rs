//! What the Phase 2 tests share: the **real** routers, and seeds for the facts
//! a grant is checked against.
//!
//! - [`flat_api`] is the cloud flat tree behind the served auth stack — the
//!   real mounts of `/orgs`, `/user/tokens`, `/auth/cli/*`, `/admin/*`,
//!   `/assume` and the rest, with `org_middleware` and the platform guards
//!   exactly where the server puts them.
//! - [`workspace_api`] / [`workspace_external`] put the workspace tree's own
//!   authorization step (`workspace_access_middleware`, the one
//!   `workspace_middleware` runs first) under the same auth stacks, around
//!   routes guarded by the real role extractors.
//!
//! Tokens are minted with `personal::create`, the function the HTTP API calls,
//! so a test states the reach it is about in one line.

use axum::extract::FromRef;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Router, middleware};
use entity::org_members::{self, OrgRole};
use entity::{app_admins, apps};
use oxy_access::Caller;
use oxy_access::role_guards::{WorkspaceAdmin, WorkspaceEditor};
use oxy_authn::authenticator::Authenticator;
use oxy_authn::built_in::BuiltInAuthenticator;
use oxy_authn::token::credential::source;
use oxy_authn::token::personal::{self, GrantSpec, NewToken};
use oxy_authz::{PlatformRole, RoleCeiling};
use oxy_workspace_runtime::request::workspace_context::workspace_access_middleware;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Fixture, call};

/// `oxy-api-documents`' routes, over detached driver ports: its ask answers
/// through them (`oxy_server::driver_seams`, depth agentic-4 B2). Concrete
/// over its own state (domain S1): built from a bare `AppState` as the mount
/// builds it from the real one, then lifted into the tree.
fn documents_routes() -> Router<oxy_server::app_state::AppState> {
    let state = oxy_server::router::bare_app_state();
    oxy_api_documents::routes(
        &oxy_server::agentic_surface::detached_drivers(),
        oxy_api_documents::DocumentsState {
            workspaces: oxy_server::surface_contexts::documents::DocumentWorkspacesAdapter::port(
                &state,
            ),
            platform: state.platform_db.clone(),
        },
    )
    .with_state(())
}

/// `oxy-api-custom-apps`' public tree, and the agent piece's
/// (`oxy-api-custom-apps-agent`, domain CA3) over detached driver ports, as
/// `oxy_server::driver_seams` builds it: its ask starts through them (depth
/// agentic-4 B3), over its own state, lifted into the tree.
fn custom_apps_public_routes() -> Router<oxy_server::app_state::AppState> {
    oxy_api_custom_apps::public_routes(custom_apps_state())
        .with_state(())
        .merge(oxy_api_custom_apps_publish::public_routes().with_state(()))
        // The serve surface's health and custom-domain handoff (custom-apps
        // split C7), as `custom_apps_seams::custom_apps_public_routes` merges them.
        .merge(
            oxy_server::custom_apps_serve_door::serve::public_routes(
                oxy_server::custom_apps_serve_public_state(&oxy_server::router::bare_app_state()),
            )
            .with_state(()),
        )
        .merge(
            oxy_server::driver_seams::custom_apps_agent_routes(
                &oxy_server::agentic_surface::detached_drivers(),
                &oxy_server::router::bare_app_state(),
            )
            .with_state(()),
        )
}

/// `oxy-api-custom-apps`' state (domain S1), built from a bare `AppState` by
/// the door the mount builds it through.
fn custom_apps_state() -> oxy_api_custom_apps::CustomAppsState {
    oxy_server::custom_apps_state(&oxy_server::router::bare_app_state())
}

/// The custom-app caches the tenancy, frontline and identity routes clear,
/// as `oxy-server` wires them (`custom_apps_contract_ports`).
fn app_caches() -> std::sync::Arc<dyn oxy_custom_apps_contracts::caches::AppCacheInvalidation> {
    std::sync::Arc::new(oxy_custom_apps::cache::ReplicaAppCacheInvalidation)
}

/// The api seam's surfaces whose routers are concrete over their own state
/// (domain S1), each applied inside the surface: tenancy (the org half and the
/// partner console, which publishes through the custom-app lifecycle this root
/// hands it), `oxy-api-github`, `oxy-api-frontline`, identity, the operating
/// graph and an org's workspace list, delete and rename (`oxy-api-workspaces`'
/// since 2026-11-16, was `build_org_routes` inside `build_global_routes`) over
/// the platform database port; org chat (`oxy-api-threads`' since 2026-11-16;
/// was `build_global_routes`, which `flat_api_surface` still builds) and
/// assume-role (`oxy-api-admin`'s since the admin split, 2026-11-20; was
/// `build_global_routes`), which `assume_binding` drives, over none.
fn concrete_api_surfaces(platform: &oxy_access::PlatformDatabase) -> Router {
    oxy_api_tenancy::routes(platform.clone(), app_caches())
        .merge(
            oxy_api_tenancy::partner_console::routes(
                oxy_server::workspace_health_ports::health_rollup(),
                app_caches(),
            )
            .layer(axum::Extension(std::sync::Arc::new(
                oxy_api_custom_apps_publish::app_lifecycle::Lifecycle {
                    publisher: crate::publisher(),
                },
            )
                as std::sync::Arc<dyn oxy_surface_core::app_lifecycle::AppLifecycle>)),
        )
        .merge(oxy_api_github::routes(platform.clone()))
        .merge(oxy_api_frontline::routes(platform.clone(), app_caches()))
        .merge(oxy_api_identity::routes(
            platform.clone(),
            std::sync::Arc::new(oxy_custom_apps::env_resolve::PointerLiveBuilds),
        ))
        .merge(oxy_api_operating_graph::routes(platform.clone()))
        .merge(oxy_api_threads::routes())
        .merge(oxy_api_workspaces::routes(platform.clone()))
        .merge(oxy_api_admin::routes(platform))
}

/// The api seam's surfaces `oxy-server` builds over its state
/// (`state_seams`): tenancy's onboarding and the notifications inbox, from the
/// same bare state `flat_api_surface` serves the rest over.
fn state_built_api_surfaces() -> Router {
    let state = oxy_server::router::bare_app_state();
    oxy_api_tenancy::onboarding::routes(oxy_api_tenancy::onboarding::OnboardingState {
        compile_host: oxy_compile::CompileHost::from_ref(&state),
        platform: state.platform_db.clone(),
        notices: oxy_server::notifications_ports::platform_notices(),
    })
    .merge(oxy_api_notifications::routes(
        oxy_api_notifications::NotificationsState {
            caches: oxy_surface_core::sub_states::SemanticCaches::from_ref(&state),
            run_queue: oxy_server::runtime_host::run_queue(),
            live_builds: std::sync::Arc::new(oxy_custom_apps::env_resolve::PointerLiveBuilds),
        },
    ))
}

/// Signing in, built over the state as `state_seams` builds it.
fn identity_public_routes() -> Router {
    let state = oxy_server::router::bare_app_state();
    oxy_api_identity::public_routes(oxy_api_identity::IdentityPublicState {
        profile: oxy_surface_core::sub_states::ServeProfile::from_ref(&state),
        observability: oxy_observability::ObservabilityHandle::new(state.observability.clone()),
        notices: oxy_server::notifications_ports::platform_notices(),
    })
}

/// The flat tree as `oxy-server` serves it: `oxy-app`'s global routes plus the
/// surfaces its `api` and `public` seams merge in and its staff-console sections
/// — the same crates, in the same order, as `api_seam_routes` and
/// `public_seam_routes` in `lib.rs`.
pub(crate) fn flat_api() -> Router {
    let platform = crate::workspace_ports::platform_db();
    // The surfaces whose routers are concrete over their own state (domain
    // S1), lifted into the tree once.
    let api_seam = concrete_api_surfaces(&platform)
        .with_state(())
        .merge(state_built_api_surfaces().with_state(()))
        .merge(documents_routes())
        .merge(
            oxy_api_custom_apps::routes(
                custom_apps_state(),
                oxy_server::custom_apps_build_check_routes(),
                oxy_server::custom_apps_environment_routes(&oxy_server::router::bare_app_state()),
                oxy_server::custom_apps_publish_routes(custom_apps_state().publisher),
                oxy_server::custom_apps_console_routes(),
            )
            .with_state(()),
        );
    let public_seam = oxy_api_frontline::public_routes()
        .with_state(())
        .merge(identity_public_routes().with_state(()))
        .merge(custom_apps_public_routes());
    oxy_server::router::flat_api_surface(
        api_seam,
        public_seam,
        // `oxy-api-billing`'s first, as `surface_seams` chains it: the usage
        // report's two sections (admin split PR 8b).
        oxy_api_billing::admin_sections()
            .into_iter()
            .chain(oxy_api_tenancy::admin_sections(app_caches()))
            // The OLTP and Airhouse consoles, tenancy's until crate-depth B2,
            // in the place they had in tenancy's list.
            .chain(oxy_api_data_plane::admin_sections())
            .chain(oxy_api_identity::admin_sections(app_caches()))
            .chain(oxy_api_custom_apps::admin_sections(custom_apps_state()))
            // The audit log, which `publish_token_mint` and `service_tokens`
            // read back, and the grant table `service_tokens` refuses a
            // service (`oxy-api-admin`'s since 2026-11-20).
            .chain(oxy_api_admin::admin_sections())
            .collect(),
        oxy_api_admin::admin_nests(agentic_runtime::state::RunObservers::none())
            .into_iter()
            // The compile console, over the compile ports its handlers take
            // (the state seam `oxy-server` builds from `AppState`).
            .chain(oxy_api_previews::admin_nests(
                oxy_server::runtime_host::compile_host(),
                std::sync::Arc::new(agentic_runtime::run_queue::DurableRunQueue),
            ))
            .collect(),
    )
}

/// `/read` asks for nothing beyond reaching the workspace; `/write` and
/// `/manage` take the guards every real write and admin route takes.
fn workspace_tree() -> Router {
    Router::new()
        .route("/read", get(|| async { StatusCode::NO_CONTENT }))
        .route(
            "/write",
            post(|_: WorkspaceEditor| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/manage",
            post(|_: WorkspaceAdmin| async { StatusCode::NO_CONTENT }),
        )
        .layer(middleware::from_fn_with_state(
            oxy_access::enforcer(),
            workspace_access_middleware,
        ))
        // The platform database port the role guards read the caller's
        // facts through, as `AppState::platform_db` carries it.
        .with_state(crate::workspace_ports::platform_db())
}

pub(crate) fn workspace_api() -> Router {
    oxy_server::router::api_auth_layers(Router::new().nest("/{workspace_id}", workspace_tree()))
}

pub(crate) fn workspace_external() -> Router {
    oxy_server::router::external_auth_layers(
        Router::new().nest("/{workspace_id}", workspace_tree()),
    )
}

pub(crate) async fn join_org(db: &DatabaseConnection, org_id: Uuid, user_id: Uuid, role: OrgRole) {
    org_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_id: ActiveValue::Set(org_id),
        user_id: ActiveValue::Set(user_id),
        role: ActiveValue::Set(role),
        created_at: ActiveValue::NotSet,
        updated_at: ActiveValue::NotSet,
    }
    .insert(db)
    .await
    .expect("seed org membership");
}

pub(crate) async fn leave_org(db: &DatabaseConnection, org_id: Uuid, user_id: Uuid) {
    org_members::Entity::delete_many()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::UserId.eq(user_id))
        .exec(db)
        .await
        .expect("remove org membership");
}

/// Oxy staff: a Global Admin grant over every org.
pub(crate) async fn make_staff(db: &DatabaseConnection, email: &str) {
    app_admins::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        email: ActiveValue::Set(email.to_string()),
        granted_by: ActiveValue::Set(None),
        created_at: ActiveValue::NotSet,
        role: ActiveValue::Set(PlatformRole::GlobalAdmin.as_str().to_string()),
        scope_all: ActiveValue::Set(true),
        updated_at: ActiveValue::NotSet,
    }
    .insert(db)
    .await
    .expect("seed staff grant");
}

/// A published app of `org_id`, published from `workspace_id`.
pub(crate) async fn published_app(
    db: &DatabaseConnection,
    org_id: Uuid,
    workspace_id: Uuid,
) -> apps::Model {
    let id = Uuid::new_v4();
    apps::ActiveModel {
        id: ActiveValue::Set(id),
        slug: ActiveValue::Set(format!("app-{}", &id.simple().to_string()[..8])),
        name: ActiveValue::Set("Token Test App".into()),
        org_id: ActiveValue::Set(org_id),
        project_id: ActiveValue::Set(workspace_id),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("acme/test".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set("s3".into()),
        source_config: ActiveValue::Set(json!({})),
        published_at: ActiveValue::Set(Some(chrono::Utc::now().into())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app")
}

/// What a minted token may reach.
#[derive(Clone)]
pub(crate) struct Reach {
    pub all_access: bool,
    pub platform: bool,
    pub partner: bool,
    pub grants: Vec<GrantSpec>,
}

impl Reach {
    /// Everything its owner reaches by membership, with no standing.
    pub(crate) fn all_access() -> Self {
        Self {
            all_access: true,
            platform: false,
            partner: false,
            grants: Vec::new(),
        }
    }

    pub(crate) fn with_platform(mut self) -> Self {
        self.platform = true;
        self
    }

    /// Only these grants.
    pub(crate) fn granted(grants: Vec<GrantSpec>) -> Self {
        Self {
            all_access: false,
            platform: false,
            partner: false,
            grants,
        }
    }
}

pub(crate) fn workspace_grant(org_id: Uuid, workspace_id: Uuid, ceiling: RoleCeiling) -> GrantSpec {
    GrantSpec {
        org_id,
        workspace_id: Some(workspace_id),
        ceiling,
    }
}

/// Every workspace in the org — the grant an org route needs.
pub(crate) fn org_grant(org_id: Uuid, ceiling: RoleCeiling) -> GrantSpec {
    GrantSpec {
        org_id,
        workspace_id: None,
        ceiling,
    }
}

/// A new-format personal token of `user_id`: `(id, secret)`.
pub(crate) async fn mint(db: &DatabaseConnection, user_id: Uuid, reach: Reach) -> (Uuid, String) {
    let minted = personal::create(
        db,
        NewToken {
            user_id,
            name: "phase 2".into(),
            all_access: reach.all_access,
            platform: reach.platform,
            partner: reach.partner,
            grants: reach.grants,
            expires_at: None,
            source: source::UI,
        },
    )
    .await
    .expect("mint a personal token");
    (minted.row.id, minted.secret)
}

/// The caller the custom-app path builds for a request carrying `secret`
/// (`custom_apps_auth::authenticate_and_authorize`, step for step): the same
/// dispatch as `/api`, then the credential attached to the user.
pub(crate) async fn custom_app_caller(fx: &Fixture, secret: &str) -> Caller {
    let mut headers = HeaderMap::new();
    headers.insert("authorization", format!("Bearer {secret}").parse().unwrap());
    let (identity, credential) = BuiltInAuthenticator::new(
        oxy_authn::token::SandboxAgent::Refuse,
        oxy_authn::ports::AuthPlatform::new(oxy_platform::ProcessPlatformDb),
    )
    .authenticate_with_credential(&headers)
    .await
    .expect("the custom-app path authenticates the credential");
    assert_eq!(identity.user_id, Some(fx.user.id));
    let user = oxy_authn::authenticated_user_from_row(fx.user.clone()).with_credential(credential);
    Caller::from_user(&user)
}

/// `GET uri` on the flat tree as `secret`.
pub(crate) async fn get_as(secret: &str, uri: &str) -> (StatusCode, Value) {
    let bearer = format!("Bearer {secret}");
    call(flat_api(), "GET", uri, &[("authorization", &bearer)], None).await
}

/// `GET uri` on the flat tree under the fixture's browser session.
pub(crate) async fn get_in_session(fx: &Fixture, uri: &str) -> (StatusCode, Value) {
    call(flat_api(), "GET", uri, &[("cookie", &fx.cookie)], None).await
}

/// The `id` of every element of a JSON array.
pub(crate) fn ids(list: &Value) -> Vec<Uuid> {
    list.as_array()
        .expect("a JSON array")
        .iter()
        .map(|item| {
            item["id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .expect("an id")
        })
        .collect()
}
