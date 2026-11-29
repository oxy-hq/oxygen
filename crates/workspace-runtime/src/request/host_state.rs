//! The runtime's host ports at the request boundary (depth E3): the state the
//! workspace middleware is mounted with, and the extractor a workspace handler
//! takes the compile ports through. Neither names `AppState`: the middleware's
//! state is this crate's own, and the extractor reads the ports from whatever
//! router state provides them (`CompileHost: FromRef<S>`), so a router whose
//! state does not carry them fails to build rather than failing a request.

use std::sync::Arc;

use axum::extract::{FromRef, FromRequestParts};
use axum::http::Extensions;
use axum::http::request::Parts;
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::ReadOnly;
use oxy_app_core::AppState;
use oxy_compile::CompileHost;

use super::workspace_context::{WorkspaceManagerMissing, WorkspaceManagerReadOnly};
use crate::project_ctx::OxyProjectContext;
use crate::runtime_host::RuntimeHost;

/// What [`super::workspace_context::workspace_middleware`] is mounted with
/// (`from_fn_with_state`): the app state, the runtime's own host ports, and
/// the [`PlatformPublisher`], all of which `oxy-server` wires. The runtime
/// reads its ports from here, never from `AppState`.
#[derive(Clone)]
pub struct WorkspaceMiddlewareState(
    pub AppState,
    pub RuntimeHost,
    pub Arc<dyn PlatformPublisher>,
);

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
pub trait PlatformPublisher: Send + Sync {
    /// Insert `ctx` into `extensions` as the facade's platform handle.
    fn publish(&self, ctx: Arc<OxyProjectContext>, extensions: &mut Extensions);
}

/// [`WorkspaceManagerReadOnly`] plus the compile ports a scan miss asks a lazy
/// compile through: the extractor of a handler that resolves a semantic scan.
/// It rejects exactly as [`WorkspaceManagerReadOnly`] does.
pub struct ScanInputs(pub WorkspaceManager<ReadOnly>, pub CompileHost);

impl<S> FromRequestParts<S> for ScanInputs
where
    S: Send + Sync,
    CompileHost: FromRef<S>,
{
    type Rejection = WorkspaceManagerMissing;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let WorkspaceManagerReadOnly(manager) =
            WorkspaceManagerReadOnly::from_request_parts(parts, state).await?;
        Ok(Self(manager, CompileHost::from_ref(state)))
    }
}

/// The database and the host ports the middleware hands the context it
/// builds, and the port it publishes that context through. One argument, so
/// the builder's parameter count stays where it was.
pub(super) type DbAndHost = (
    Option<Arc<sea_orm::DatabaseConnection>>,
    RuntimeHost,
    Arc<dyn PlatformPublisher>,
);
