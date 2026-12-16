//! Workspace context trait.
//!
//! `agentic-automation` needs workspace capabilities (file listing, database
//! access, integration access, path resolution) but does NOT depend on `oxy`.
//!
//! [`WorkspaceContext`] is made of three pieces, each in the crate that owns
//! its types (depth E7):
//!
//! - [`ConnectorProvider`] in `agentic_core::connector`: `get_connector`,
//!   `string_literal`;
//! - [`SemanticWorkspace`] in `agentic-semantic`: database configs, the
//!   semantic-engine cache and the local-rollup short-circuit;
//! - [`WorkspaceHost`] in `agentic-runtime`: paths, compiled artifacts,
//!   integrations, secrets and side-effect reviews.
//!
//! A host implements the three pieces and gets `WorkspaceContext` from the
//! blanket impl below, so it does not depend on this domain crate
//! (`oxy-workspace-runtime` does exactly that). A type may instead implement
//! `WorkspaceContext` directly, as the test fakes do; it then must not
//! implement all three pieces, or the two impls conflict.
//!
//! The method docs live on the pieces; each method here links to its own.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use agentic_core::connector::{ConnectorProvider, DatabaseConnector, StringLiteral};
use agentic_core::workspace_host::WorkspaceHost;
use oxy_airlayer_compat::query::SemanticWorkspace;

use crate::refresh_key_cache::RefreshKeyCache;
use agentic_core::step_review::{HttpReview, SqlReview};
use agentic_core::workspace_host::{ContextRoot, IntegrationConfig, WorkspaceReadError};

/// Minimal workspace interface needed by the automation engine.
///
/// Every method has the same signature and default as the piece it comes
/// from. Implemented for every `ConnectorProvider + SemanticWorkspace +
/// WorkspaceHost` by the blanket impl below, which forwards every method
/// (defaults included) to the piece, so the piece's override is what runs.
#[async_trait::async_trait]
pub trait WorkspaceContext: Send + Sync {
    /// See [`WorkspaceHost::workspace_path`].
    fn workspace_path(&self) -> Option<&Path>;

    /// See [`WorkspaceHost::context_root`]. The same default, `is_dir()`
    /// filter included: a declared working copy that is not on this node
    /// resolves like none at all, to [`ContextRoot::absent`] — never the
    /// empty path, which would glob the process's current directory.
    async fn context_root(&self) -> ContextRoot {
        self.workspace_path()
            .filter(|p| p.is_dir())
            .and_then(|p| ContextRoot::fs(p.to_path_buf()).ok())
            .unwrap_or_else(ContextRoot::absent)
    }

    /// See [`WorkspaceHost::working_root`].
    async fn working_root(&self) -> ContextRoot {
        self.context_root().await
    }

    /// See [`SemanticWorkspace::database_configs`].
    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig>;

    /// See [`ConnectorProvider::get_connector`].
    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String>;

    /// See [`ConnectorProvider::string_literal`].
    fn string_literal(&self, _database: &str) -> Option<StringLiteral> {
        None
    }

    /// See [`WorkspaceHost::get_integration`].
    async fn get_integration(&self, name: &str) -> Result<IntegrationConfig, String>;

    /// See [`WorkspaceHost::fetch_secret`].
    async fn fetch_secret(&self, _name: &str) -> Option<String> {
        None
    }

    /// See [`WorkspaceHost::store_secret`].
    async fn store_secret(&self, _name: &str, _value: &str) -> Result<(), String> {
        Err("secret persistence is not supported in this context".to_string())
    }

    /// See [`WorkspaceHost::review_sql`].
    async fn review_sql(&self, _database: &str, _sql: &str) -> Result<SqlReview, String> {
        Ok(SqlReview::Proceed)
    }

    /// See [`WorkspaceHost::review_http`].
    async fn review_http(&self, _method: &str, _url: &str) -> HttpReview {
        HttpReview::Proceed
    }

    /// See [`WorkspaceHost::egress_tenant`].
    fn egress_tenant(&self) -> Option<uuid::Uuid> {
        None
    }

    /// See [`WorkspaceHost::list_automation_files`].
    async fn list_automation_files(&self) -> Result<Vec<PathBuf>, String>;

    /// See [`WorkspaceHost::resolve_automation_yaml`].
    async fn resolve_automation_yaml(
        &self,
        automation_ref: &str,
    ) -> Result<String, WorkspaceReadError>;

    /// See [`SemanticWorkspace::refresh_key_cache`].
    fn refresh_key_cache(&self) -> Option<Arc<RwLock<RefreshKeyCache>>> {
        None
    }

    /// See [`SemanticWorkspace::preagg_renewal_threshold_secs`].
    fn preagg_renewal_threshold_secs(&self) -> u64 {
        120
    }

    /// See [`SemanticWorkspace::preagg_workspace_id`].
    fn preagg_workspace_id(&self) -> Option<uuid::Uuid> {
        None
    }

    /// See [`SemanticWorkspace::rollup_manifests`]. No default, for the same
    /// reason.
    fn rollup_manifests(&self) -> Option<Arc<dyn oxy_airlayer_compat::query::RollupManifests>>;

    /// See [`SemanticWorkspace::preagg_blob`].
    fn preagg_blob(&self) -> Option<oxy_airlayer_compat::query::BlobConfig> {
        None
    }

    /// See [`SemanticWorkspace::preagg_require_fresh`].
    fn preagg_require_fresh(&self) -> bool {
        false
    }

    /// See [`SemanticWorkspace::semantic_engine_cache`].
    fn semantic_engine_cache(
        &self,
    ) -> Option<(
        std::sync::Arc<oxy_airlayer_compat::SemanticEngineCache>,
        uuid::Uuid,
    )> {
        None
    }

    /// See [`SemanticWorkspace::preagg_context`].
    fn preagg_context(&self) -> Option<oxy_airlayer_compat::query::PreaggContext> {
        Some(oxy_airlayer_compat::query::PreaggContext {
            workspace_id: self.preagg_workspace_id()?,
            cache: self.refresh_key_cache()?,
            manifests: self.rollup_manifests()?,
            renewal_threshold_secs: self.preagg_renewal_threshold_secs(),
            blob: self.preagg_blob(),
            require_fresh: self.preagg_require_fresh(),
        })
    }

    /// See [`WorkspaceHost::resolve_pipeline_yaml`].
    async fn resolve_pipeline_yaml(&self, _pipeline_ref: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    /// See [`WorkspaceHost::compiled_revision`].
    fn compiled_revision(&self) -> Option<uuid::Uuid> {
        None
    }

    /// See [`WorkspaceHost::request_compile`].
    async fn request_compile(&self) -> bool {
        false
    }

    /// See [`WorkspaceHost::resolve_sql_file`].
    async fn resolve_sql_file(&self, _sql_ref: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// The host path: a type that implements the three pieces is a
/// `WorkspaceContext`. Every method forwards explicitly, the defaulted ones
/// too, so a host's override in a piece is never shadowed by this trait's
/// default.
#[async_trait::async_trait]
impl<T> WorkspaceContext for T
where
    T: ConnectorProvider + SemanticWorkspace + WorkspaceHost,
{
    fn workspace_path(&self) -> Option<&Path> {
        WorkspaceHost::workspace_path(self)
    }

    async fn context_root(&self) -> ContextRoot {
        WorkspaceHost::context_root(self).await
    }

    async fn working_root(&self) -> ContextRoot {
        WorkspaceHost::working_root(self).await
    }

    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        SemanticWorkspace::database_configs(self)
    }

    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        ConnectorProvider::get_connector(self, name).await
    }

    fn string_literal(&self, database: &str) -> Option<StringLiteral> {
        ConnectorProvider::string_literal(self, database)
    }

    async fn get_integration(&self, name: &str) -> Result<IntegrationConfig, String> {
        WorkspaceHost::get_integration(self, name).await
    }

    async fn fetch_secret(&self, name: &str) -> Option<String> {
        WorkspaceHost::fetch_secret(self, name).await
    }

    async fn store_secret(&self, name: &str, value: &str) -> Result<(), String> {
        WorkspaceHost::store_secret(self, name, value).await
    }

    async fn review_sql(&self, database: &str, sql: &str) -> Result<SqlReview, String> {
        WorkspaceHost::review_sql(self, database, sql).await
    }

    async fn review_http(&self, method: &str, url: &str) -> HttpReview {
        WorkspaceHost::review_http(self, method, url).await
    }

    fn egress_tenant(&self) -> Option<uuid::Uuid> {
        WorkspaceHost::egress_tenant(self)
    }

    async fn list_automation_files(&self) -> Result<Vec<PathBuf>, String> {
        WorkspaceHost::list_automation_files(self).await
    }

    async fn resolve_automation_yaml(
        &self,
        automation_ref: &str,
    ) -> Result<String, WorkspaceReadError> {
        WorkspaceHost::resolve_automation_yaml(self, automation_ref).await
    }

    fn refresh_key_cache(&self) -> Option<Arc<RwLock<RefreshKeyCache>>> {
        SemanticWorkspace::refresh_key_cache(self)
    }

    fn preagg_renewal_threshold_secs(&self) -> u64 {
        SemanticWorkspace::preagg_renewal_threshold_secs(self)
    }

    fn preagg_workspace_id(&self) -> Option<uuid::Uuid> {
        SemanticWorkspace::preagg_workspace_id(self)
    }

    fn rollup_manifests(&self) -> Option<Arc<dyn oxy_airlayer_compat::query::RollupManifests>> {
        SemanticWorkspace::rollup_manifests(self)
    }

    fn preagg_blob(&self) -> Option<oxy_airlayer_compat::query::BlobConfig> {
        SemanticWorkspace::preagg_blob(self)
    }

    fn preagg_require_fresh(&self) -> bool {
        SemanticWorkspace::preagg_require_fresh(self)
    }

    fn semantic_engine_cache(
        &self,
    ) -> Option<(
        std::sync::Arc<oxy_airlayer_compat::SemanticEngineCache>,
        uuid::Uuid,
    )> {
        SemanticWorkspace::semantic_engine_cache(self)
    }

    fn preagg_context(&self) -> Option<oxy_airlayer_compat::query::PreaggContext> {
        SemanticWorkspace::preagg_context(self)
    }

    async fn resolve_pipeline_yaml(&self, pipeline_ref: &str) -> Result<Option<String>, String> {
        WorkspaceHost::resolve_pipeline_yaml(self, pipeline_ref).await
    }

    fn compiled_revision(&self) -> Option<uuid::Uuid> {
        WorkspaceHost::compiled_revision(self)
    }

    async fn request_compile(&self) -> bool {
        WorkspaceHost::request_compile(self).await
    }

    async fn resolve_sql_file(&self, sql_ref: &str) -> Result<Option<String>, String> {
        WorkspaceHost::resolve_sql_file(self, sql_ref).await
    }
}
