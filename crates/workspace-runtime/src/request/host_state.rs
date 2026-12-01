//! The runtime's host ports at the request boundary (depth E3): the state the
//! workspace middleware is mounted with, and the extractor a workspace handler
//! takes the compile ports through. Neither names `AppState`: the middleware's
//! state is this crate's own ([`WorkspaceRequestState`], depth E11), and the
//! extractor reads the ports from whatever router state provides them
//! (`CompileHost: FromRef<S>`), so a router whose state does not carry them
//! fails to build rather than failing a request. [`WithLocalDuckDb`] does the
//! same for the local DuckDB pool (depth G5b).

use std::sync::Arc;

use agentic_connector::LocalDuckDb;
use axum::extract::{FromRef, FromRequestParts};
use axum::http::Extensions;
use axum::http::request::Parts;

use crate::project_ctx::OxyProjectContext;
use crate::runtime_host::RuntimeHost;

/// What [`super::workspace_context::workspace_middleware`] is mounted with
/// (`from_fn_with_state`): the request state below, the runtime's own host
/// ports, the [`PlatformPublisher`] and the [`IdeForwarder`], all of which
/// `oxy-server` wires. The runtime reads nothing from `AppState`.
#[derive(Clone)]
pub struct WorkspaceMiddlewareState(
    pub WorkspaceRequestState,
    pub RuntimeHost,
    pub Arc<dyn PlatformPublisher>,
    pub Arc<dyn IdeForwarder>,
);

/// The platform database port (`entity::platform_db::PlatformDb`) the
/// authorization decisions read through: the same type as
/// `oxy_server_authz::PlatformDatabase`, named here because this crate does
/// not depend on `oxy-server-authz`.
pub type PlatformDatabase =
    Arc<dyn entity::platform_db::PlatformDb<Error = oxy_shared::errors::OxyError>>;

/// What the workspace middleware reads of the host's state (depth E11): the
/// seven values it took from `oxy_app_core::AppState` before this crate stopped
/// naming that type. `oxy-server` builds it from its `AppState`
/// (`crates/server/src/workspace_request_state.rs`); every field is required.
/// The two `Option`s are the host's own optional state, copied as they are,
/// not a default for a missing wire.
#[derive(Clone)]
pub struct WorkspaceRequestState {
    /// The authority port (`contracts-authz`, T1): who the caller is in this
    /// workspace, the Factory-access and preview-pin decisions.
    pub authz: Arc<dyn contracts_authz::AuthzEnforcer>,
    /// The platform database port the Factory-access and preview-pin decisions
    /// read the caller's facts through (`AppState::platform_db`, domain wave D).
    pub platform_db: PlatformDatabase,
    /// The agentic store's database, `None` when the host runs no agentic
    /// state (`AppState::agentic_state`'s `db`).
    pub agentic_db: Option<Arc<sea_orm::DatabaseConnection>>,
    /// The node's Layer-1 refresh-key cache, `None` with no preagg worker
    /// (`agentic-semantic`, T1).
    pub preagg_cache: Option<crate::preagg_context::SharedRefreshKeyCache>,
    /// The process-published renewal threshold; `None` means the workspace's
    /// own setting decides.
    pub preagg_renewal_threshold_secs: Option<u64>,
    /// The parsed-layer cache (`oxy-airlayer-compat`, T0).
    pub semantic_layer_cache: Arc<oxy_airlayer_compat::SemanticLayerCache>,
    /// The compiled-engine cache (`oxy-airlayer-compat`, T0).
    pub semantic_engine_cache: Arc<oxy_airlayer_compat::SemanticEngineCache>,
}

/// The workspace middleware's fail-safe relay to the ide node (depth E10).
///
/// A serve replica with no compiled config for a workspace forwards the
/// request to the ide, which serves it from its working copy, rather than
/// answering 503 while the lazy compile lands. The relay itself
/// (`OXY_IDE_UPSTREAM`, the loop guard, the proxy hop) is the role layer's, so
/// the middleware asks through this port. Required: [`WorkspaceMiddlewareState`]
/// cannot be built without one. The one production implementation is
/// `oxy-server`'s `IdeProxyForwarder`, over `oxy_app_core::pods::ide_proxy`.
pub trait IdeForwarder: Send + Sync {
    /// The ide upstream to relay `request` to, or `None` when this pod relays
    /// nothing (no upstream configured: local, single node) or `request` was
    /// already relayed once (the loop guard).
    fn fail_safe_upstream(&self, request: &axum::http::Request<axum::body::Body>)
    -> Option<String>;

    /// Relay `request` to `upstream` as the fail-safe and answer with the ide's
    /// response.
    fn forward_fail_safe<'a>(
        &'a self,
        upstream: &'a str,
        request: axum::http::Request<axum::body::Body>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = axum::response::Response> + Send + 'a>>;
}

/// Publishes a request's project context as the facade's platform handle.
///
/// `workspace_middleware` builds an [`OxyProjectContext`] per request, and
/// every agentic handler extracts it as `Extension<Arc<dyn PlatformContext>>`
/// (`agentic_pipeline::platform`). Coercing to that handle needs the facade in
/// scope, which this crate does not depend on since depth E6 (5/5), so the
/// middleware hands the context to this port and the composition root inserts
/// it. Required: [`WorkspaceMiddlewareState`] cannot be built without one, so
/// a router that forgets it does not compile. The one production
/// implementation is `oxy-server`'s `PipelinePlatformPublisher`.
///
/// Since depth E11 it also publishes the preagg cache extension handlers
/// extract (`oxy_app_core::preagg_cache_ctx::PreaggCacheCtx`), another type
/// this crate cannot name: the same job, inserting what the composition root
/// owns.
pub trait PlatformPublisher: Send + Sync {
    /// Insert `ctx` into `extensions` as the facade's platform handle.
    fn publish(&self, ctx: Arc<OxyProjectContext>, extensions: &mut Extensions);

    /// Insert the request's preagg cache and renewal threshold into
    /// `extensions` as the handlers' `PreaggCacheCtx`, exactly the two values
    /// given.
    fn publish_preagg(
        &self,
        cache: Option<crate::preagg_context::SharedRefreshKeyCache>,
        renewal_threshold_secs: Option<u64>,
        extensions: &mut Extensions,
    );
}

/// The database and the host ports the middleware hands the context it
/// builds, and the port it publishes that context through. One argument, so
/// the builder's parameter count stays where it was.
pub(super) type DbAndHost = (
    Option<Arc<sea_orm::DatabaseConnection>>,
    RuntimeHost,
    Arc<dyn PlatformPublisher>,
);

/// An extractor `E` plus the process's local-directory DuckDB pool, read from
/// router state (depth G5b): what a handler that connects without a
/// `RuntimeHost` takes the [`LocalDuckDb`] port through. It rejects exactly as
/// `E` does, and forwards `E`'s own bounds, so a typestate gate on `E` (the
/// working-copy extractor's `IdeRouterState`) still holds through it. The
/// pool comes from router state (`&'static dyn LocalDuckDb: FromRef<S>`,
/// `AppState`'s in production), so a router whose state carries none does not
/// build rather than failing a request.
pub struct WithLocalDuckDb<E>(pub E, pub &'static dyn LocalDuckDb);

impl<S, E> FromRequestParts<S> for WithLocalDuckDb<E>
where
    S: Send + Sync,
    E: FromRequestParts<S>,
    &'static dyn LocalDuckDb: FromRef<S>,
{
    type Rejection = E::Rejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let inner = E::from_request_parts(parts, state).await?;
        Ok(Self(inner, <&'static dyn LocalDuckDb>::from_ref(state)))
    }
}
