//! The workspace-manager extractors over the ports (domain S7-3a), typed over
//! `oxy_config::workspace_source` rather than `oxy`'s `WorkspaceManager<S>`,
//! so a surface takes them without naming `oxy`. Since domain S7-5 they are
//! the only ones: oxy's concrete twins of the same names
//! (`oxy_config_loader::adapters::workspace::extract`) were deleted once every surface had
//! moved here (S7-3b).
//!
//! Each reads the value its publisher left through
//! `oxy_config::workspace_request_values` (oxy's `publish_manager`, behind
//! both `workspace_middleware` and `local_context`); the publishers cannot
//! name this crate, so the key lives in the kernel.
//!
//! The route-classification type gate is the `S: IdeRouterState` bound on
//! [`WorkspaceManagerWorkingCopy`]'s impl, kept verbatim: a handler that asks
//! for a working copy still cannot be mounted on a state that is not the
//! IDE's.

use std::future::Future;
use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use oxy_config::workspace_request_values;
use oxy_config::workspace_source::{WorkingCopySource, WorkspaceSecretWrites, WorkspaceSource};
use oxy_shared::fleet_role::{IdeRouterState, NeedsRecompileMarker};
use uuid::Uuid;

/// The workspace with its working copy: only on a process that owns the
/// files, and only on a router whose state is the IDE's.
#[derive(Clone)]
pub struct WorkspaceManagerWorkingCopy(pub Arc<dyn WorkingCopySource>);

/// The workspace with no working-copy requirement. A handler that only reads
/// what the compile boundary carries takes this, so its signature states that
/// it needs no disk, and a later edit that reaches for one fails to build.
///
/// It reads its own value rather than downgrading the working copy, so a pod
/// that publishes no working copy keeps serving every handler that never
/// needed a disk.
#[derive(Clone)]
pub struct WorkspaceManagerReadOnly(pub Arc<dyn WorkspaceSource>);

impl<S> FromRequestParts<S> for WorkspaceManagerReadOnly
where
    S: Send + Sync,
{
    type Rejection = WorkspaceManagerMissing;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = workspace_request_values::read_only(&parts.extensions)
            .map(WorkspaceManagerReadOnly)
            .ok_or_else(|| WorkspaceManagerMissing::from_parts(parts));
        async move { result }
    }
}

impl<S: IdeRouterState + Send + Sync> FromRequestParts<S> for WorkspaceManagerWorkingCopy {
    type Rejection = WorkspaceManagerMissing;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = workspace_request_values::working_copy(&parts.extensions)
            .map(WorkspaceManagerWorkingCopy)
            .ok_or_else(|| WorkspaceManagerMissing::from_parts(parts));
        async move { result }
    }
}

/// The workspace's secret write port, with the workspace it writes for
/// (domain S7-3b(v)): what a handler that stores a secret takes (the OAuth
/// authorize routes). Published beside the read-only source on every request,
/// so it resolves on any pod, and rejects as [`WorkspaceManagerReadOnly`] does
/// when nothing was published.
#[derive(Clone)]
pub struct WorkspaceSecretWriter {
    pub workspace_id: Uuid,
    pub writes: Arc<dyn WorkspaceSecretWrites>,
}

impl<S> FromRequestParts<S> for WorkspaceSecretWriter
where
    S: Send + Sync,
{
    type Rejection = WorkspaceManagerMissing;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = match (
            workspace_request_values::read_only(&parts.extensions),
            workspace_request_values::secret_writes(&parts.extensions),
        ) {
            (Some(source), Some(writes)) => Ok(WorkspaceSecretWriter {
                workspace_id: source.workspace_id(),
                writes,
            }),
            _ => Err(WorkspaceManagerMissing::from_parts(parts)),
        };
        async move { result }
    }
}

/// Why no workspace was attached to this request: a 503 the frontend branches
/// on, so its status, body and headers are a contract, pinned by
/// `workspace_manager_tests` (since domain S7-5 the only copy; oxy's twin
/// was deleted with its extractors).
///
/// - `needs_recompile: None`: the workspace path or `config.yml` is
///   unreachable, a setup or a filesystem problem.
/// - `needs_recompile: Some(id)`: a serve replica refused to fall through to
///   a filesystem it does not have, because the compile boundary produced no
///   usable config. The middleware has already enqueued a compile, so the
///   frontend retries behind a spinner.
pub struct WorkspaceManagerMissing {
    pub needs_recompile: Option<Uuid>,
}

impl WorkspaceManagerMissing {
    /// A serve replica that short-circuited the filesystem fallback left a
    /// marker behind; promote it to the structured rejection.
    fn from_parts(parts: &Parts) -> Self {
        WorkspaceManagerMissing {
            needs_recompile: parts
                .extensions
                .get::<NeedsRecompileMarker>()
                .map(|m| m.workspace_id),
        }
    }
}

impl IntoResponse for WorkspaceManagerMissing {
    fn into_response(self) -> Response {
        match self.needs_recompile {
            Some(workspace_id) => {
                let mut response = (
                    StatusCode::SERVICE_UNAVAILABLE,
                    axum::Json(serde_json::json!({
                        "error": "Workspace has no current compiled revision on this replica. A compile has been enqueued; please retry shortly.",
                        "workspace_id": workspace_id,
                        "needs_recompile": true,
                    })),
                )
                    .into_response();
                // Correlation only, for an interceptor and for the logs.
                if let Ok(value) = axum::http::HeaderValue::from_str(&workspace_id.to_string()) {
                    response
                        .headers_mut()
                        .insert("x-oxy-needs-recompile", value);
                }
                // What the frontend branches on: `shouldRetryWorkspaceQuery`
                // gives a materialising workspace the long retry leash at
                // `Retry-After`, everything else three retries.
                response.headers_mut().insert(
                    oxy_shared::fleet_role::HEADER_UNAVAILABLE,
                    axum::http::HeaderValue::from_static("workspace-materializing"),
                );
                response.headers_mut().insert(
                    axum::http::header::RETRY_AFTER,
                    axum::http::HeaderValue::from_static("5"),
                );
                response
            }
            None => (
                StatusCode::SERVICE_UNAVAILABLE,
                axum::Json(serde_json::json!({
                    "error": "Workspace configuration is not available. Check that the workspace path is accessible and config.yml is valid."
                })),
            )
                .into_response(),
        }
    }
}

#[cfg(test)]
#[path = "workspace_manager_tests.rs"]
mod tests;
