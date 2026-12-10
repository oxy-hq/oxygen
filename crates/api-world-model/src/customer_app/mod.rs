//! The world model's customer-app twins: what a custom-app bundle reads
//! through the SDK (`useWorldModel`, `useWorldModelInstances`,
//! `useMeasureBreakdown`, peer cohorts) at
//! `/api/projects/{project_id}/semantic/{world-model*,cohort}`.
//!
//! The IDE serves the same model on the workspace tree (`crate::graph`,
//! `crate::cohort`), and both answer from `oxy_world_model::{graph, cohort}`.
//! What differs is how a caller gets in and what it may see. A bundle passes
//! the customer-app gate, inline (session cookie or API key), so these routes
//! ride `SurfaceSeams::public` outside the auth stack, as they did in
//! `oxy-app`'s public tree. Every read is scoped to the viewer's reach. The
//! gate, the project context, the compile-boundary scan, the project-scoped
//! result cache are the data plane's (the workspace runtime's
//! `semantic_boundary`, shared with the metric-tree twins in
//! `oxy-api-custom-apps`), reached through this crate's
//! [`crate::ports::CustomAppBoundaries`] (domain S3-3); the error envelope is
//! `oxy_workspace_request::custom_app_http`. The gate and the viewer's reach
//! are the custom-apps domain's, so they sit behind the same port too: its
//! `oxy-server` adapter runs them (`surface_contexts::world_model`), and this
//! crate names nothing of `oxy-custom-apps`.

use axum::Json;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::ports::{CustomAppBoundaries, CustomAppBoundary, GatedViewer};
use uuid::Uuid;

pub mod cohort;
pub mod world_model;

/// Run the customer-app gate chain, then the workspace runtime's semantic
/// boundary at the gate's caller and pin, through the port
/// ([`CustomAppBoundaries::enter`]). The gate runs first, so a request that
/// fails it never reaches the boundary or its body parse. Returns the gated
/// viewer beside the boundary: the twins read the viewer, the connection and
/// the org from it.
///
/// `oxy-api-custom-apps` runs the same chain for the metric-tree twins
/// (`custom_apps_gates::enter_semantic_boundary`); both answer a refusal with
/// `oxy_host_dispatch::gate_response::gate_refusal`.
///
/// `boundaries` is the port the surface state carries
/// ([`crate::WorldModelState::boundaries`]).
pub async fn enter_semantic_boundary(
    headers: &HeaderMap,
    project_id: Uuid,
    boundaries: &dyn CustomAppBoundaries,
) -> Result<(GatedViewer, Box<dyn CustomAppBoundary>), Response> {
    boundaries.enter(headers, project_id).await
}

/// Serialize `value`, store it in `boundary`'s result cache under `(ns, key)`,
/// and respond with the JSON body. Only successful responses reach here —
/// errors are never cached.
pub(crate) fn cache_store<T: Serialize>(
    boundary: &dyn CustomAppBoundary,
    ns: &'static str,
    key: &str,
    value: &T,
) -> Response {
    match serde_json::to_vec(value) {
        Ok(bytes) => boundary.cache_store(ns, key, bytes),
        Err(e) => {
            tracing::error!("semantic-analysis serialize failed: {e}");
            Json(value).into_response()
        }
    }
}
