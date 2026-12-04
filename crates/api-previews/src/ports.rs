//! The driven port the previews surface opens a preview's platform and its
//! Airhouse backend through (domain S3-7, P-2). `oxy-server` implements it over
//! the workspace runtime (`surface_contexts::previews`), so this crate names no
//! `oxy-workspace-runtime`: the platform a preview run drives on
//! (`PreviewPlatformContext`) and the pooled, preview-minted Airhouse backend
//! (`AirhouseBackend`, on the runtime's connection pool) stay there.

use std::sync::Arc;

use agentic_connector::preview_airhouse::{PreviewAirhouseBackend, PreviewAirhousePorts};
use agentic_runtime::platform::PlatformContext;
use agentic_runtime::preview_sample::SandboxSource;
use airhouse::preview_sql::PreviewNamespace;
use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// Why a preview's platform could not be opened, and whether trying again
/// later can help (a transient failure leaves the run to be driven again;
/// any other retires it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewOpenError {
    pub message: String,
    pub transient: bool,
}

impl std::fmt::Display for PreviewOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PreviewOpenError {}

/// A preview run's platform: what it drives on, and, for an Airway sample,
/// the sandbox it samples from and why its destination was refused, if it was.
pub trait PreviewPlatform: Send + Sync {
    /// The platform the preview's run executes on.
    fn platform(&self) -> Arc<dyn PlatformContext>;
    /// The registered sandbox an Airway sample reads, when there is one.
    fn sample_sandbox(&self) -> Option<SandboxSource>;
    /// The platform's own words when it refused the sample's destination.
    fn sample_refusal(&self) -> Option<String>;
}

/// Opens previews over the workspace runtime.
#[async_trait]
pub trait PreviewContexts: Send + Sync {
    /// The workspace's own Airhouse backend for preview `ns` of
    /// `workspace_id`: preview-minted credentials, pooled per identity.
    fn airhouse_backend(
        &self,
        workspace_id: Uuid,
        ns: &PreviewNamespace,
    ) -> Arc<dyn PreviewAirhouseBackend>;

    /// The platform for the preview run `row`, its managed-Airhouse writes
    /// going to `airhouse`.
    async fn open(
        &self,
        db: &DatabaseConnection,
        row: &entity::workspace_preview_runs::Model,
        airhouse: Arc<dyn PreviewAirhousePorts>,
    ) -> Result<Arc<dyn PreviewPlatform>, PreviewOpenError>;
}
