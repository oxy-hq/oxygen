//! The workspace-manager extractors (depth G4b, wave G; they were
//! `oxy_workspace_runtime::request::workspace_context`'s): the two newtypes a
//! workspace handler takes the manager through, and the rejection both answer
//! with when the middleware attached none.
//!
//! They live beside [`WorkspaceManager`] because they name it, and every API
//! crate shares them, so no T3 crate can hold them (G-DESIGN F5; the
//! `contracts-authz` extractors are the precedent). The route-classification
//! type gate is the `S: IdeRouterState` bound on
//! [`WorkspaceManagerWorkingCopy`]'s impl, moved verbatim: a handler that asks
//! for a working copy still cannot be mounted through `route_fleet`.

use std::future::Future;

use axum::extract::{FromRef, FromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use oxy_compile::CompileHost;
use oxy_shared::fleet_role::{IdeRouterState, NeedsRecompileMarker};
use uuid::Uuid;

use super::manager::WorkspaceManager;
use crate::config::{ReadOnly, WorkingCopy};

#[derive(Clone)]
pub struct WorkspaceManagerWorkingCopy(pub WorkspaceManager<WorkingCopy>);

/// The same workspace manager with the filesystem capability dropped.
///
/// A handler that only reads data the compile boundary carries takes this
/// instead, and the compiler then refuses `workspace_path()`, `resolve_state_dir()`
/// and the workspace-file walks. The point is not that the value differs — it is
/// the same manager — but that the handler's signature now states what it needs,
/// and a later edit that reaches for the disk fails to build instead of failing
/// on three pods out of four.
///
/// It reads its own extension rather than downgrading the `WorkingCopy` one, so that a
/// pod which stops publishing `WorkspaceManager<WorkingCopy>` keeps serving every handler
/// that never needed a disk.
pub struct WorkspaceManagerReadOnly(pub WorkspaceManager<ReadOnly>);

impl<S> FromRequestParts<S> for WorkspaceManagerReadOnly
where
    S: Send + Sync,
{
    type Rejection = WorkspaceManagerMissing;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = parts
            .extensions
            .get::<WorkspaceManager<ReadOnly>>()
            .cloned()
            .map(WorkspaceManagerReadOnly)
            .ok_or_else(|| WorkspaceManagerMissing {
                needs_recompile: parts
                    .extensions
                    .get::<NeedsRecompileMarker>()
                    .map(|m| m.workspace_id),
            });

        async move { result }
    }
}

/// Why the workspace manager wasn't attached to this request. The two
/// flavors carry different operator + UX semantics:
///
/// - `NotAvailable`: the workspace path / config.yml is unreachable. The
///   user needs to fix their setup or the operator needs to debug a real
///   FS problem.
/// - `NeedsRecompile`: a serve replica refused to fall through to the
///   workspace FS (which it doesn't have) because the compile boundary
///   couldn't produce a usable config. The middleware has already
///   lazy-enqueued a Compile TaskSpec; the FE should retry shortly.
///   Triggered by either an absent / stale revision, or a compile-blob
///   deserialise failure (e.g. workspace `5ce5c011` with a schema-
///   drifted `DuckDBOptions`). Response carries the
///   `X-Oxy-Needs-Recompile` header so the FE can distinguish this from
///   a generic 503.
pub struct WorkspaceManagerMissing {
    pub needs_recompile: Option<Uuid>,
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
                // Correlation only — the workspace_id, for an interceptor and
                // for the logs. Nothing in the frontend branches on it.
                if let Ok(value) = axum::http::HeaderValue::from_str(&workspace_id.to_string()) {
                    response
                        .headers_mut()
                        .insert("x-oxy-needs-recompile", value);
                }
                // What the frontend actually branches on. `shouldRetryWorkspaceQuery`
                // gives a materialising workspace 24 retries at `Retry-After`
                // (~2 minutes) behind a spinner, and everything else three.
                // Without these two headers this 503 took the three-retry path
                // and surfaced as a generic load failure — for a workspace whose
                // compile had already been enqueued one line above and would have
                // landed well inside the long leash.
                //
                // Same state as `workspaces::handlers`' producer from the caller's
                // side: the workspace's data is not ready on this instance yet,
                // and waiting is the correct response. That the ide is missing a
                // working copy and a replica is missing a revision is a difference
                // the frontend has no use for.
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

impl<S: IdeRouterState + Send + Sync> FromRequestParts<S> for WorkspaceManagerWorkingCopy {
    type Rejection = WorkspaceManagerMissing;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = parts
            .extensions
            .get::<WorkspaceManager<WorkingCopy>>()
            .cloned()
            .map(WorkspaceManagerWorkingCopy)
            .ok_or_else(|| {
                // A serve replica that short-circuited the FS fallback left
                // this marker behind; promote it to a structured rejection.
                let needs_recompile = parts
                    .extensions
                    .get::<NeedsRecompileMarker>()
                    .map(|m| m.workspace_id);
                WorkspaceManagerMissing { needs_recompile }
            });

        async move { result }
    }
}

/// [`WorkspaceManagerReadOnly`] plus the compile ports a scan miss asks a lazy
/// compile through: the extractor of a handler that resolves a semantic scan.
/// It rejects exactly as [`WorkspaceManagerReadOnly`] does. Moved here from
/// `oxy_workspace_runtime::request::host_state` in depth G5b, beside the
/// extractor it wraps, so the runtime names no `WorkspaceManager`.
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

#[cfg(test)]
#[path = "extract_tests.rs"]
mod tests;
