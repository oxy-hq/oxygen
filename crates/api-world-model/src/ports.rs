//! What this surface reads the workspace runtime through (domain S3-3,
//! DOMAIN-DESIGN §19.4/§19.5), so it never names `oxy-workspace-runtime`:
//!
//! - the warehouse, through the shared workspace SQL port
//!   ([`oxy_workspace_request::WorkspaceSql`]);
//! - the semantic scan and the query executors, through the shared
//!   metric-executor port ([`oxy_workspace_request::WorkspaceMetricExecutors`]);
//! - the custom-app twins' way in (the custom-app gate, the viewer's reach)
//!   and their semantic boundary (the gated caller's context, its scan, the
//!   layer load and the result cache), through this surface's own
//!   [`CustomAppBoundaries`]. The gate is the custom-apps domain's, so this
//!   crate names it only through the port (an ACL: `oxy-server` translates).
//!
//! Each has one production implementation in `oxy-server`
//! (`crates/server/src/workspace_sql.rs`,
//! `crates/server/src/workspace_metric_executors.rs` and
//! `crates/server/src/surface_contexts/world_model.rs`).

use std::sync::Arc;

use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::Response;
use oxy_config::scan_dir::ScanDir;
use oxy_config::workspace_source::WorkingCopySource;
use oxy_surface_core::operating_graph::reach::Reach;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// The viewer the custom-app gate admitted, as the twins read it.
#[derive(Clone)]
pub struct GatedViewer {
    /// The gate's live connection, reused for the operating-graph reads so a
    /// request pays for one connect.
    pub db: DatabaseConnection,
    /// The org that owns the workspace (the gate refuses one without).
    pub org_id: Uuid,
    /// The authenticated user.
    pub user_id: Uuid,
    /// The caller of `ctx.user`, WITH the credential the request arrived with
    /// (`oxy_access::Caller::from_user`): the viewer's reach reads it.
    pub caller: oxy_authz::Caller,
}

/// One custom-app request's semantic boundary: the caller the gate admitted,
/// the workspace their context reads, and the scan it resolved.
pub trait CustomAppBoundary: Send + Sync {
    /// The workspace the context reads, config face and run face alike.
    fn source(&self) -> Arc<dyn WorkingCopySource>;

    /// The scan the boundary resolved: the compiled revision's files on a
    /// serve replica, the working copy's directory where one is held.
    fn scan(&self) -> ScanDir;

    /// The cached JSON answer for `(ns, key)` in this request's partition
    /// (its project, and its staging pin when it has one), unless `refresh`.
    fn cache_lookup(&self, ns: &'static str, key: &str, refresh: bool) -> Option<Response>;

    /// Store `body` (serialized JSON) under `(ns, key)` in this request's
    /// partition, and answer with it.
    fn cache_store(&self, ns: &'static str, key: &str, body: Vec<u8>) -> Response;
}

/// How a custom-app request gets in: the custom-app gate, then the semantic
/// boundary it admits the viewer to.
#[async_trait]
pub trait CustomAppBoundaries: Send + Sync {
    /// Run the custom-app gate (auth → origin → workspace → org membership)
    /// for `project_id`, then open the semantic boundary (the project context
    /// and its scan, compile boundary first) at the gate's caller and staging
    /// pin. The gate runs first, so a request that fails it never reaches the
    /// boundary. A gate refusal is the `gate_refusal` envelope
    /// `oxy-api-custom-apps` answers with; on a stateless replica with nothing
    /// compiled, the `503 + X-Oxy-Needs-Recompile` response (a compile has
    /// been asked for).
    async fn enter(
        &self,
        headers: &HeaderMap,
        project_id: Uuid,
    ) -> Result<(GatedViewer, Box<dyn CustomAppBoundary>), Response>;

    /// `ctx.user.reach` for the gated viewer: their standing in the app
    /// (`app_id`, when the request names one) and the org, and the positions
    /// they hold, through the rule (`reach_of`). A failed read is nowhere.
    async fn viewer_reach(
        &self,
        viewer: &GatedViewer,
        project_id: Uuid,
        app_id: Option<Uuid>,
    ) -> Reach;

    /// Parse the semantic model from `scan` on the blocking pool, under the
    /// request's Sentry hub; the refusal is the response.
    async fn load_layer(
        &self,
        scan: ScanDir,
    ) -> Result<oxy_airlayer_compat::SemanticLayer, Response>;
}
