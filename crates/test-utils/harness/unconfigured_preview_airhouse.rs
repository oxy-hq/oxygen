//! The preview Airhouse port tests drive preview runs with when they cannot
//! name `oxy-api-previews` (the workspace runtime's own tests, which sit below
//! it, and other surfaces' tests, which rule S3 keeps off it): what the
//! workspace's own (`oxy_api_previews::airhouse_ports::WorkspaceAirhouse`)
//! answers on a deployment with no Airhouse configured, which a test process
//! is. Every write stays held, so no schema is ever made. Included by `#[path]`
//! (from `compile_from_git_support.rs`, and by the integration groups that
//! hand `CallerRunResolver::shared` a port).

use std::sync::Arc;

use agentic_connector::preview_airhouse::{
    PipelineWriter, PreviewAirhouseBackend, PreviewAirhousePorts, PreviewSchemaError,
    PreviewSchemas, SandboxRefusal, Writers,
};
use oxy_workspace_runtime::preview_airhouse::AirhouseBackend;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// The port (module doc).
pub(crate) struct UnconfiguredPreviewAirhouse;

const NO_AIRHOUSE: &str = "Airhouse is not configured on this deployment";

/// No schema is made where every write is held.
struct NoSchemas;

#[async_trait::async_trait]
impl PreviewSchemas for NoSchemas {
    async fn ensure_schema(
        &self,
        _db: &DatabaseConnection,
        _live_schema: &str,
        _run_id: &str,
    ) -> Result<String, PreviewSchemaError> {
        Err(PreviewSchemaError::Ddl(NO_AIRHOUSE.into()))
    }
}

impl UnconfiguredPreviewAirhouse {
    pub(crate) fn shared() -> Arc<dyn PreviewAirhousePorts> {
        Arc::new(Self)
    }
}

#[async_trait::async_trait]
impl PreviewAirhousePorts for UnconfiguredPreviewAirhouse {
    fn backend(
        &self,
        workspace_id: Uuid,
        ns: &airhouse::preview_sql::PreviewNamespace,
    ) -> Arc<dyn PreviewAirhouseBackend> {
        Arc::new(AirhouseBackend::new(
            workspace_id,
            ns.clone(),
            oxy_surface_core::config::BootConfig::current()
                .airhouse_pool
                .ceiling(),
        ))
    }

    fn schemas(
        &self,
        _workspace_id: Uuid,
        _ns: &airhouse::preview_sql::PreviewNamespace,
    ) -> Arc<dyn PreviewSchemas> {
        Arc::new(NoSchemas)
    }

    async fn check_sandbox(
        &self,
        _db: &DatabaseConnection,
        _workspace_id: Uuid,
        _sandbox: &agentic_runtime::preview_sample::SandboxSource,
    ) -> Result<(), SandboxRefusal> {
        Err(SandboxRefusal::Internal(NO_AIRHOUSE.into()))
    }

    async fn deployment_writers(&self) -> Result<Writers, String> {
        Ok(Writers::Unavailable(NO_AIRHOUSE.into()))
    }

    async fn confine_writer(
        &self,
        _workspace_id: Uuid,
        _ns: &airhouse::preview_sql::PreviewNamespace,
        _schemas: &[String],
    ) -> Result<Writers, String> {
        Ok(Writers::Unavailable(NO_AIRHOUSE.into()))
    }

    fn catalog(&self) -> Option<String> {
        None
    }

    async fn pipeline_writer(
        &self,
        _workspace_id: Uuid,
        _ns: &airhouse::preview_sql::PreviewNamespace,
        _schemas: &[String],
    ) -> Result<PipelineWriter, String> {
        Ok(PipelineWriter::Unavailable(NO_AIRHOUSE.into()))
    }
}
