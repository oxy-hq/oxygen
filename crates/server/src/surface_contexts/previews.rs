//! `oxy-api-previews`' port ([`oxy_api_previews::ports::PreviewContexts`]) over
//! the workspace runtime (domain S3-7, P-2): a preview run's platform
//! (`PreviewPlatformContext`) and the workspace's pooled, preview-minted
//! Airhouse backend (`AirhouseBackend`, on the runtime's connection pool).
//!
//! Standalone, so `oxy-api-previews`' tests `#[path]`-include it.

use std::sync::Arc;

use agentic_connector::preview_airhouse::{PreviewAirhouseBackend, PreviewAirhousePorts};
use agentic_runtime::platform::PlatformContext;
use agentic_runtime::preview_sample::SandboxSource;
use airhouse::preview_sql::PreviewNamespace;
use oxy_api_previews::ports::{PreviewContexts, PreviewOpenError, PreviewPlatform};
use oxy_workspace_runtime::preview_airhouse::AirhouseBackend;
use oxy_workspace_runtime::preview_ctx::PreviewPlatformContext;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// [`PreviewContexts`] over the runtime host a preview's platform is built
/// with.
pub struct PreviewContextsAdapter {
    host: RuntimeHost,
}

impl PreviewContextsAdapter {
    /// The port over `host`.
    pub fn port(host: RuntimeHost) -> Arc<dyn PreviewContexts> {
        Arc::new(Self { host })
    }
}

/// An opened preview platform.
struct OpenedPreview(Arc<PreviewPlatformContext>);

impl PreviewPlatform for OpenedPreview {
    fn platform(&self) -> Arc<dyn PlatformContext> {
        self.0.clone()
    }

    fn sample_sandbox(&self) -> Option<SandboxSource> {
        self.0.sample().and_then(|s| s.sandbox()).cloned()
    }

    fn sample_refusal(&self) -> Option<String> {
        self.0.sample().and_then(|s| s.refusal())
    }
}

#[async_trait::async_trait]
impl PreviewContexts for PreviewContextsAdapter {
    fn airhouse_backend(
        &self,
        workspace_id: Uuid,
        ns: &PreviewNamespace,
    ) -> Arc<dyn PreviewAirhouseBackend> {
        Arc::new(AirhouseBackend::new(
            workspace_id,
            ns.clone(),
            oxy_surface_core::config::BootConfig::current()
                .airhouse_pool
                .ceiling(),
        ))
    }

    async fn open(
        &self,
        db: &DatabaseConnection,
        row: &entity::workspace_preview_runs::Model,
        airhouse: Arc<dyn PreviewAirhousePorts>,
    ) -> Result<Arc<dyn PreviewPlatform>, PreviewOpenError> {
        PreviewPlatformContext::new_with(db, row, airhouse, &self.host)
            .await
            .map(|platform| Arc::new(OpenedPreview(Arc::new(platform))) as Arc<dyn PreviewPlatform>)
            .map_err(|e| PreviewOpenError {
                transient: e.is_transient(),
                message: e.to_string(),
            })
    }
}
