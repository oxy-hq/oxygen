//! Middleware used only by the local-mode router. Replaces `workspace_middleware`
//! for the single-tenant local server.
//!
//! Contract: the caller has already been authenticated by `auth_middleware`
//! running in guest-only mode, so `AuthenticatedUser` is already in extensions.
//! This middleware:
//!   1. Resolves the workspace directory via `resolve_local_workspace_path()`
//!      (walks up from CWD looking for config.yml).
//!   2. Fabricates an in-memory `workspaces::Model` at `LOCAL_WORKSPACE_ID`
//!      (Uuid::nil()). No DB read.
//!   3. Builds a `WorkspaceManager` from that path and attaches the full
//!      extension set: the `Model`, `EffectiveWorkspaceRole(Owner)`, and the
//!      `WorkspaceManager` itself.
//!
//! Local mode has no orgs, so no `OrgMembership` extension is inserted. Any
//! handler that calls `OrgMembershipExtractor` must not be mounted on the
//! local router.

use crate::router::AppState;
use axum::extract::State;
use axum::{
    http::{Request, StatusCode},
    middleware::Next,
    response::Response,
};
use chrono::Utc;
use entity::workspaces::{Model as WorkspaceModel, WorkspaceStatus};
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use oxy_authz::EffectiveWorkspaceRole;
use oxy_authz::WorkspaceRole;
use oxy_config_loader::adapters::workspace::builder::WorkspaceBuilder;
use oxy_config_loader::config::resolve_local_workspace_path;
use oxy_platform::secrets::secret_manager::SecretManagerService;
use oxy_platform::secrets::store::SecretsManager;
use oxy_shared::serve_mode::LOCAL_WORKSPACE_ID;
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;
use uuid::Uuid;

pub async fn local_context_middleware(
    State(app_state): State<AppState>,
    mut request: Request<axum::body::Body>,
    next: Next,
) -> Result<Response, StatusCode> {
    let resolved_path = resolve_local_workspace_path().ok();

    let now = Utc::now().into();
    let (status, path_str) = match &resolved_path {
        Some(p) => (
            WorkspaceStatus::Ready,
            Some(p.to_string_lossy().into_owned()),
        ),
        None => {
            tracing::debug!(
                "local mode: no config.yml resolvable; continuing without WorkspaceManager"
            );
            (WorkspaceStatus::Failed, None)
        }
    };

    let workspace = WorkspaceModel {
        id: LOCAL_WORKSPACE_ID,
        name: "local".to_string(),
        git_namespace_id: None,
        git_remote_url: None,
        created_at: now,
        updated_at: now,
        path: path_str,
        last_opened_at: None,
        created_by: None,
        org_id: None,
        status,
        error: None,
        monthly_vlm_budget_micros: None,
        current_revision_id: None,
        default_branch: None,
        repo_subdir: None,
        default_branch_attempted_at: None,
    };

    request.extensions_mut().insert(workspace.clone());
    request
        .extensions_mut()
        .insert(EffectiveWorkspaceRole(WorkspaceRole::Owner));

    let user_id = local_user_id(&request);
    // Same DB handle the cloud-mode `workspace_context` middleware feeds
    // OxyProjectContext with — required for anomaly tools AND, since
    // oxygen-internal #2505, for compile_dispatcher() to resolve in this
    // local-mode HTTP path. None when AgenticState isn't wired (CLI / pure
    // test paths); the context's db stays None and the gated tools fall
    // back gracefully.
    let agentic_db = app_state
        .agentic_state
        .as_ref()
        .map(|s| std::sync::Arc::new(s.db.clone()));
    if resolved_path.is_some() {
        attach_workspace_manager(
            &mut request,
            &workspace,
            user_id,
            app_state.preagg_cache.clone(),
            app_state.preagg_renewal_threshold_secs,
            agentic_db,
            app_state.semantic_layer_cache.clone(),
        )
        .await?;
    }
    // Always expose the preagg cache + threshold to handlers via a typed
    // extension so endpoints like POST /semantic can resolve preagg without
    // routing through OxyProjectContext. Mirrors the cloud-mode middleware.
    request.extensions_mut().insert(PreaggCacheCtx {
        cache: app_state.preagg_cache,
        renewal_threshold_secs: app_state.preagg_renewal_threshold_secs,
    });
    // The same key the cloud middleware leaves them under, read by
    // `oxy-workspace-request`'s cache extractors (domain S3).
    oxy_airlayer_compat::request_caches::insert(
        request.extensions_mut(),
        oxy_airlayer_compat::request_caches::RequestCaches {
            layers: app_state.semantic_layer_cache,
            engines: app_state.semantic_engine_cache,
            workspace_id: LOCAL_WORKSPACE_ID,
        },
    );
    Ok(next.run(request).await)
}

/// Read the local-mode authenticated user's id from request extensions.
/// `auth_middleware` runs before this middleware in guest-only mode and
/// inserts an [`oxy_authz::AuthenticatedUser`] for the local seed user;
/// returns `None` if it didn't (e.g. a never-authenticated request path).
fn local_user_id(request: &Request<axum::body::Body>) -> Option<Uuid> {
    request
        .extensions()
        .get::<oxy_authz::AuthenticatedUser>()
        .map(|u| u.id)
}

/// Builds the `WorkspaceManager` and inserts it into request extensions.
/// Best-effort: failures are logged and the request continues without the
/// manager (matches the behavior of `workspace_context::try_attach_workspace_manager`).
async fn attach_workspace_manager(
    request: &mut Request<axum::body::Body>,
    workspace_row: &WorkspaceModel,
    user_id: Option<Uuid>,
    preagg_cache: Option<std::sync::Arc<std::sync::RwLock<RefreshKeyCache>>>,
    preagg_renewal_threshold_secs: Option<u64>,
    agentic_db: Option<std::sync::Arc<sea_orm::DatabaseConnection>>,
    _semantic_layer_cache: std::sync::Arc<oxy_surface_core::workspace_cache::SemanticLayerCache>,
) -> Result<(), StatusCode> {
    // The caller already resolved this path and put it on the fabricated row.
    // Asking `effective_workspace_path` for it back was a round trip: with
    // `branch = None` that function returns `row.path` verbatim. It also put
    // this file on the backdoor allowlist, which is supposed to name places that
    // reach the working copy WITHOUT a manager — and a list that overstates the
    // problem is a list people stop reading.
    let effective_path = workspace_row.path.as_ref().ok_or_else(|| {
        tracing::error!("local_context: fabricated workspace row has no path");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    let mut builder = match WorkspaceBuilder::new(LOCAL_WORKSPACE_ID)
        .with_working_copy(
            effective_path,
            None,
            oxy_config_loader::config::OnMissing::Fail,
        )
        .await
    {
        Ok(b) => b,
        Err(e) => {
            tracing::error!("local_context: failed to load config.yml: {}", e);
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };

    match SecretsManager::from_database_with_env_fallback(SecretManagerService::new(
        LOCAL_WORKSPACE_ID,
    )) {
        Ok(secrets_manager) => builder = builder.with_secrets_manager(secrets_manager),
        Err(_) => {
            tracing::warn!("local_context: failed to create secrets manager, continuing without it")
        }
    }

    let workspace_manager = match builder.build().await {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(
                "local_context: failed to build workspace manager: {}, continuing",
                e
            );
            return Ok(());
        }
    };

    let mut ctx = oxy_workspace_runtime::project_ctx::OxyProjectContext::new(
        workspace_manager.clone(),
        &crate::runtime_host::runtime_host(),
    );
    // Mirror the cloud-mode `workspace_context` middleware: anomaly tools
    // and (since #2505) compile_dispatcher both gate on this handle.
    if let Some(db) = agentic_db {
        ctx = ctx.with_db(db);
    }
    if let Some(uid) = user_id {
        ctx = ctx.with_subject(uid);
    }
    // Local mode is a single-user deployment where the seeded guest is
    // unconditionally the workspace Owner — there is no UI for switching
    // roles in local mode. Setting `Owner` here lets `airhouse_managed`
    // mints carry `admin` role for local queries.
    ctx = ctx.with_role(WorkspaceRole::Owner);
    if let Some(cache) = preagg_cache {
        ctx = ctx.with_preagg_cache(cache);
    }
    if let Some(secs) = preagg_renewal_threshold_secs {
        ctx = ctx.with_preagg_renewal_threshold_secs(secs);
    }
    let project_ctx = std::sync::Arc::new(ctx);
    let platform: std::sync::Arc<dyn agentic_pipeline::platform::PlatformContext> =
        project_ctx.clone();
    // BOTH extensions, like `workspace_middleware`. `WorkspaceManagerReadOnly`
    // reads its own — it does not downgrade the disk one — so publishing only
    // `WorkingCopy` here left every read-only handler with no extension to
    // find, and its extractor answers a missing extension with 503. In
    // `--local` that is every request from boot, because local mode owns its
    // files and no route is proxied anywhere else to cover it.
    //
    // `into_read_only`, not `without_working_copy`: local mode HAS the files,
    // and the read-only slot carries them so a boundary miss still falls
    // through to the working copy — which in local mode is the only source
    // there is.
    //
    // Through `publish_manager`, the opener's own publisher, so the
    // extractors (`oxy_workspace_request`'s, over the port values) resolve
    // here exactly as they do behind `workspace_middleware`. `true`: local
    // mode owns its files.
    oxy_config_loader::adapters::workspace::publish_manager(
        request.extensions_mut(),
        workspace_manager,
        true,
    );
    request.extensions_mut().insert(platform);
    request.extensions_mut().insert(project_ctx);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::{Router, body::Body};
    use std::sync::{Arc, Mutex};
    use tower::ServiceExt;

    /// The middleware must not 500 when no config.yml is resolvable — it
    /// must still run the handler with a fabricated workspace Model that
    /// has `path: None` and `status: Failed`.
    #[tokio::test]
    async fn tolerates_missing_config_and_inserts_model_with_no_path() {
        // Point CWD at a directory with no config.yml and no ancestors with one.
        // Tests run in the same process; no other test in this file depends on CWD.
        let tmp = tempfile::TempDir::new().expect("tempdir");
        std::env::set_current_dir(tmp.path()).expect("set cwd");

        let captured: Arc<Mutex<Option<WorkspaceModel>>> = Arc::new(Mutex::new(None));
        let captured_clone = captured.clone();

        let app_state = AppState {
            enterprise: false,
            internal: false,
            mode: oxy_shared::serve_mode::ServeMode::Local,
            observability: None,
            startup_cwd: std::path::PathBuf::new(),
            preagg_cache: None,
            preagg_renewal_threshold_secs: None,
            agentic_state: None,
            semantic_layer_cache: oxy_surface_core::workspace_cache::new_semantic_layer_cache(),
            semantic_engine_cache: oxy_surface_core::workspace_cache::new_semantic_engine_cache(),
            authz: oxy_access::enforcer(),
            compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(),
            monitoring: crate::runtime_host::monitoring(),
            compiled_revisions: oxy_compile_runtime::compiled_revisions(),
            workspace_opener: crate::workspace_ports::workspace_opener(),
            local_duckdb: crate::workspace_ports::local_duckdb(),
            feature_flags: crate::workspace_ports::feature_flags(),
            metric_usage: crate::workspace_ports::metric_usage(),
            tenancy: crate::workspace_ports::tenancy_membership(),
            platform_db: crate::workspace_ports::platform_db(),
            compile_dispatcher: std::sync::Arc::new(
                crate::compile_dispatcher::OxyCompileDispatcherFactory,
            ),
        };

        let app = Router::new()
            .route(
                "/probe",
                get(move |request: Request<Body>| {
                    let cap = captured_clone.clone();
                    async move {
                        let ws = request
                            .extensions()
                            .get::<WorkspaceModel>()
                            .cloned()
                            .expect("workspace model in extensions");
                        *cap.lock().unwrap() = Some(ws);
                        axum::http::StatusCode::OK.into_response()
                    }
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                app_state,
                local_context_middleware,
            ));

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/probe")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .expect("oneshot");
        assert_eq!(resp.status(), axum::http::StatusCode::OK);

        let ws = captured.lock().unwrap().clone().expect("model captured");
        assert_eq!(ws.id, LOCAL_WORKSPACE_ID);
        assert!(
            ws.path.is_none(),
            "fabricated model must have path: None when no config.yml"
        );
        assert_eq!(ws.status, WorkspaceStatus::Failed);
    }
}
