//! [`PlatformAsWorkspace`]: a platform handle as automation's
//! [`WorkspaceContext`].
//!
//! [`PlatformContext`] lives in `agentic-runtime` and names no domain crate, so
//! automation's [`WorkspaceContext`] is not its supertrait (depth agentic-4,
//! A1), and `dyn PlatformContext` no longer upcasts to `dyn WorkspaceContext`.
//! It does not need to: `WorkspaceContext` is exactly the three workspace
//! pieces, which `PlatformContext` has, and automation's blanket impl makes
//! any sized type with the pieces one. This newtype is that sized type. It
//! forwards every method of every piece, the defaulted ones too, so the
//! handle's own override is what runs, as it did through the supertrait
//! (`tests::every_piece_method_is_forwarded`).
//!
//! Generic over the holder, so it serves an owned handle
//! (`PlatformAsWorkspace(arc)`, for an `Arc<dyn WorkspaceContext>`) and a
//! borrowed one (`&PlatformAsWorkspace(&*platform)`, for a
//! `&dyn WorkspaceContext`) alike.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use agentic_automation::WorkspaceContext;
use agentic_automation::refresh_key_cache::RefreshKeyCache;
use agentic_connector::{DatabaseConnector, StringLiteral};
use agentic_runtime::step_review::{HttpReview, SqlReview};
use agentic_runtime::workspace_host::{ContextRoot, IntegrationConfig, WorkspaceReadError};

use super::{ConnectorProvider, PlatformContext, SemanticWorkspace, WorkspaceHost};

/// A platform handle, held by `D` (an `Arc`, a reference), seen as automation's
/// [`WorkspaceContext`] through the three workspace pieces it forwards.
pub struct PlatformAsWorkspace<D>(pub D);

/// `platform` as an owned `Arc<dyn WorkspaceContext>`, for the automation and
/// airway entry points that keep one.
pub fn workspace_of(platform: &Arc<dyn PlatformContext>) -> Arc<dyn WorkspaceContext> {
    Arc::new(PlatformAsWorkspace(platform.clone()))
}

#[async_trait::async_trait]
impl<D> ConnectorProvider for PlatformAsWorkspace<D>
where
    D: Deref + Send + Sync,
    D::Target: PlatformContext,
{
    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        ConnectorProvider::get_connector(&*self.0, name).await
    }

    fn string_literal(&self, database: &str) -> Option<StringLiteral> {
        ConnectorProvider::string_literal(&*self.0, database)
    }
}

impl<D> SemanticWorkspace for PlatformAsWorkspace<D>
where
    D: Deref + Send + Sync,
    D::Target: PlatformContext,
{
    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        SemanticWorkspace::database_configs(&*self.0)
    }

    fn refresh_key_cache(&self) -> Option<Arc<RwLock<RefreshKeyCache>>> {
        SemanticWorkspace::refresh_key_cache(&*self.0)
    }

    fn preagg_renewal_threshold_secs(&self) -> u64 {
        SemanticWorkspace::preagg_renewal_threshold_secs(&*self.0)
    }

    fn preagg_workspace_id(&self) -> Option<uuid::Uuid> {
        SemanticWorkspace::preagg_workspace_id(&*self.0)
    }

    fn rollup_manifests(&self) -> Option<Arc<dyn oxy_airlayer_compat::query::RollupManifests>> {
        SemanticWorkspace::rollup_manifests(&*self.0)
    }

    fn preagg_blob(&self) -> Option<oxy_airlayer_compat::query::BlobConfig> {
        SemanticWorkspace::preagg_blob(&*self.0)
    }

    fn preagg_require_fresh(&self) -> bool {
        SemanticWorkspace::preagg_require_fresh(&*self.0)
    }

    fn semantic_engine_cache(
        &self,
    ) -> Option<(Arc<oxy_airlayer_compat::SemanticEngineCache>, uuid::Uuid)> {
        SemanticWorkspace::semantic_engine_cache(&*self.0)
    }

    fn preagg_context(&self) -> Option<oxy_airlayer_compat::query::PreaggContext> {
        SemanticWorkspace::preagg_context(&*self.0)
    }
}

#[async_trait::async_trait]
impl<D> WorkspaceHost for PlatformAsWorkspace<D>
where
    D: Deref + Send + Sync,
    D::Target: PlatformContext,
{
    fn workspace_path(&self) -> Option<&Path> {
        WorkspaceHost::workspace_path(&*self.0)
    }

    async fn context_root(&self) -> ContextRoot {
        WorkspaceHost::context_root(&*self.0).await
    }

    async fn working_root(&self) -> ContextRoot {
        WorkspaceHost::working_root(&*self.0).await
    }

    async fn get_integration(&self, name: &str) -> Result<IntegrationConfig, String> {
        WorkspaceHost::get_integration(&*self.0, name).await
    }

    async fn fetch_secret(&self, name: &str) -> Option<String> {
        WorkspaceHost::fetch_secret(&*self.0, name).await
    }

    async fn store_secret(&self, name: &str, value: &str) -> Result<(), String> {
        WorkspaceHost::store_secret(&*self.0, name, value).await
    }

    async fn review_sql(&self, database: &str, sql: &str) -> Result<SqlReview, String> {
        WorkspaceHost::review_sql(&*self.0, database, sql).await
    }

    async fn review_http(&self, method: &str, url: &str) -> HttpReview {
        WorkspaceHost::review_http(&*self.0, method, url).await
    }

    fn egress_tenant(&self) -> Option<uuid::Uuid> {
        WorkspaceHost::egress_tenant(&*self.0)
    }

    async fn list_automation_files(&self) -> Result<Vec<PathBuf>, String> {
        WorkspaceHost::list_automation_files(&*self.0).await
    }

    async fn resolve_automation_yaml(
        &self,
        automation_ref: &str,
    ) -> Result<String, WorkspaceReadError> {
        WorkspaceHost::resolve_automation_yaml(&*self.0, automation_ref).await
    }

    async fn resolve_pipeline_yaml(&self, pipeline_ref: &str) -> Result<Option<String>, String> {
        WorkspaceHost::resolve_pipeline_yaml(&*self.0, pipeline_ref).await
    }

    fn compiled_revision(&self) -> Option<uuid::Uuid> {
        WorkspaceHost::compiled_revision(&*self.0)
    }

    async fn request_compile(&self) -> bool {
        WorkspaceHost::request_compile(&*self.0).await
    }

    async fn resolve_sql_file(&self, sql_ref: &str) -> Result<Option<String>, String> {
        WorkspaceHost::resolve_sql_file(&*self.0, sql_ref).await
    }
}

#[cfg(test)]
#[path = "as_workspace_tests.rs"]
mod tests;
