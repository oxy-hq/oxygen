//! The workspace SQL execute and the semantic scan as this surface takes them
//! (domain S3-3): the workspace a handler reads, beside the ports
//! ([`crate::ports::SemanticPorts`]) that run and resolve through the
//! workspace runtime. The execute's wire types are `oxy-workspace-request`'s,
//! re-exported so the handlers name one module.

pub(crate) use oxy_workspace_request::{ResultFormat, SQLParams, SemanticQueryResponse, WithState};

/// The read-only workspace with the surface's ports beside it: what a handler
/// that resolves a scan or runs SQL takes.
pub(crate) type WithPorts = WithState<crate::WorkspaceManagerReadOnly, crate::ports::SemanticPorts>;

/// The request's semantic scan, compile boundary first, or the `503` a node
/// with no model to read answers (a compile has been asked for: retry).
pub(crate) async fn resolve_scan(
    ports: &crate::ports::SemanticPorts,
    workspace: &dyn oxy_config::workspace_source::WorkspaceSource,
) -> Result<
    oxy_workspace_request::MetricScan,
    (
        axum::http::StatusCode,
        axum::extract::Json<oxy_workspace_request::refusal::ErrorResponse>,
    ),
> {
    ports
        .executors
        .resolve_scan(workspace)
        .await
        .map_err(|message| {
            oxy_workspace_request::refusal::semantic_err(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                message,
            )
        })
}
