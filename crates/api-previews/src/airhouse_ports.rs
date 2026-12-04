//! The workspace's own Airhouse behind the preview Airhouse port
//! (`agentic_connector::preview_airhouse::PreviewAirhousePorts`):
//! preview credentials from the token broker, schemas registered and then
//! created on a system Writer (`oxy_previews::registry`, `crate::ddl_airhouse`), and
//! a registered sandbox checked by the previews sources guard.
//!
//! The port is the workspace runtime's; this is its production
//! implementation, and `oxy-server` wires it ([`WorkspaceAirhouse::shared`])
//! into every resolver that drives a preview run. It came up here from
//! `oxy-workspace-runtime`'s `preview_airhouse::ports` in depth E4
//! (2026-11-29), so the runtime does not depend on `oxy-previews`. The
//! registry and sources calls go through [`RegistrySchemas`] and
//! [`check_sandbox`], which the DuckDB stand-in (`crate::airhouse_duckdb`)
//! shares, so what a refusal says is the previews registry's own words on
//! both.

use std::sync::Arc;

use crate::ddl_airhouse::AirhousePreviewDdl;
use agentic_connector::preview_airhouse::{
    PipelineWriter, PreviewAirhouseBackend, PreviewAirhousePorts, PreviewSchemaError,
    PreviewSchemas, SandboxRefusal, Writers,
};
use agentic_runtime::preview_sample::SandboxSource;
use airhouse::BrokerError;
use airhouse::preview_sql::PreviewNamespace;
use async_trait::async_trait;
use oxy_previews::ddl::SchemaCreator;
use oxy_previews::registry::{self, RegistryError};
use oxy_previews::sources::SourceRequestError;
use sea_orm::DatabaseConnection;

use crate::ports::PreviewContexts;
use uuid::Uuid;

/// The workspace's Airhouse: preview credentials from the token broker,
/// schemas created on a system Writer (`ddl_airhouse`). Its batches' backend
/// (the runtime's pooled preview connections) comes through `contexts`, which
/// `oxy-server` wires (domain S3-7).
#[derive(Clone)]
pub struct WorkspaceAirhouse {
    contexts: Arc<dyn PreviewContexts>,
}

impl WorkspaceAirhouse {
    pub fn shared(contexts: Arc<dyn PreviewContexts>) -> Arc<dyn PreviewAirhousePorts> {
        Arc::new(Self { contexts })
    }
}

const NOT_CONFIGURED: &str = "Airhouse is not configured on this deployment";

/// One preview's schemas through the previews registry, created with `ddl`
/// (one per preview run, so its connection is reused). The registry's error
/// is carried arm for arm, rendered as it renders.
pub struct RegistrySchemas<D> {
    workspace_id: Uuid,
    ns: PreviewNamespace,
    ddl: D,
}

impl<D: SchemaCreator + 'static> RegistrySchemas<D> {
    pub fn shared(workspace_id: Uuid, ns: PreviewNamespace, ddl: D) -> Arc<dyn PreviewSchemas> {
        Arc::new(Self {
            workspace_id,
            ns,
            ddl,
        })
    }
}

#[async_trait]
impl<D: SchemaCreator> PreviewSchemas for RegistrySchemas<D> {
    async fn ensure_schema(
        &self,
        db: &DatabaseConnection,
        live_schema: &str,
        run_id: &str,
    ) -> Result<String, PreviewSchemaError> {
        registry::ensure_schema(
            db,
            &self.ddl,
            self.workspace_id,
            &self.ns,
            live_schema,
            run_id,
            registry::schema_ttl(),
        )
        .await
        .map_err(schema_error)
    }
}

/// The registry's error as the port's, arm for arm.
fn schema_error(e: RegistryError) -> PreviewSchemaError {
    match e {
        RegistryError::Refused(r) => PreviewSchemaError::Refused(r),
        RegistryError::Db(e) => PreviewSchemaError::Db(e.to_string()),
        RegistryError::Ddl(e) => PreviewSchemaError::Ddl(e.to_string()),
    }
}

/// [`PreviewAirhousePorts::check_sandbox`] through the previews sources guard.
pub async fn check_sandbox(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    sandbox: &SandboxSource,
) -> Result<(), SandboxRefusal> {
    oxy_previews::sources::check_sandbox(db, workspace_id, sandbox)
        .await
        .map_err(|e| match e {
            SourceRequestError::Internal(e) => SandboxRefusal::Internal(e),
            refused => SandboxRefusal::Refused(refused.to_string()),
        })
}

#[async_trait]
impl PreviewAirhousePorts for WorkspaceAirhouse {
    fn backend(
        &self,
        workspace_id: Uuid,
        ns: &PreviewNamespace,
    ) -> Arc<dyn PreviewAirhouseBackend> {
        self.contexts.airhouse_backend(workspace_id, ns)
    }

    fn schemas(&self, workspace_id: Uuid, ns: &PreviewNamespace) -> Arc<dyn PreviewSchemas> {
        RegistrySchemas::shared(
            workspace_id,
            ns.clone(),
            AirhousePreviewDdl::new(workspace_id, ns.clone()),
        )
    }

    async fn check_sandbox(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        sandbox: &SandboxSource,
    ) -> Result<(), SandboxRefusal> {
        check_sandbox(db, workspace_id, sandbox).await
    }

    async fn deployment_writers(&self) -> Result<Writers, String> {
        let Some(broker) = airhouse::token_broker() else {
            return Ok(Writers::Unavailable(NOT_CONFIGURED.into()));
        };
        match broker.scopes_preview_writers().await {
            Ok(true) => Ok(Writers::Confined),
            Ok(false) => Ok(Writers::Unavailable(
                BrokerError::ScopedWritersUnsupported.to_string(),
            )),
            Err(e) => writers_after(e),
        }
    }

    async fn confine_writer(
        &self,
        workspace_id: Uuid,
        ns: &PreviewNamespace,
        schemas: &[String],
    ) -> Result<Writers, String> {
        let Some(broker) = airhouse::token_broker() else {
            return Ok(Writers::Unavailable(NOT_CONFIGURED.into()));
        };
        let minted = broker
            .mint_for_preview(
                workspace_id,
                ns,
                schemas,
                airhouse::UserRole::Writer,
                airhouse::DEFAULT_INTERNAL_TTL,
            )
            .await;
        match minted {
            // Cached by the broker: the batch's own mint finds it.
            Ok(_) => Ok(Writers::Confined),
            Err(e) => writers_after(e),
        }
    }

    fn catalog(&self) -> Option<String> {
        airhouse::ducklake_catalog()
    }

    /// Minted like a step's batch Writer (`mint_for_preview`, which refuses a
    /// Writer Airhouse did not confine), on the primary wire endpoint.
    async fn pipeline_writer(
        &self,
        workspace_id: Uuid,
        ns: &PreviewNamespace,
        schemas: &[String],
    ) -> Result<PipelineWriter, String> {
        let (Some(broker), Some(endpoint)) = (airhouse::token_broker(), airhouse::wire_endpoint())
        else {
            return Ok(PipelineWriter::Unavailable(NOT_CONFIGURED.into()));
        };
        let minted = broker
            .mint_for_preview(
                workspace_id,
                ns,
                schemas,
                airhouse::UserRole::Writer,
                airhouse::DEFAULT_INTERNAL_TTL,
            )
            .await;
        let cred = match minted {
            Ok(cred) => cred,
            Err(e) => {
                return match writers_after(e)? {
                    Writers::Unavailable(why) => Ok(PipelineWriter::Unavailable(why)),
                    Writers::Confined => Err("a refused mint read as confined".into()),
                };
            }
        };
        Ok(PipelineWriter::Dsn(format!(
            "postgresql://{}:{}@{}:{}/{}",
            urlencoding::encode(&cred.username),
            urlencoding::encode(&cred.password),
            endpoint.host,
            endpoint.port,
            urlencoding::encode(&cred.tenant),
        )))
    }
}

/// A broker error, read as "this Airhouse cannot confine a preview Writer"
/// (writes stay held) or as a failure of the step.
fn writers_after(e: BrokerError) -> Result<Writers, String> {
    match e {
        BrokerError::ScopedWritersUnsupported
        | BrokerError::UnscopedWriter { .. }
        | BrokerError::CapabilitiesUnanswered(_) => Ok(Writers::Unavailable(e.to_string())),
        other => Err(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_writer_airhouse_cannot_confine_holds_everything_else_fails() {
        for held in [
            BrokerError::ScopedWritersUnsupported,
            BrokerError::UnscopedWriter {
                asked: vec!["preview_k_abc123__s".into()],
                echoed: None,
            },
            BrokerError::CapabilitiesUnanswered(std::time::Duration::from_secs(10)),
        ] {
            assert!(
                matches!(writers_after(held), Ok(Writers::Unavailable(_))),
                "held"
            );
        }
        let refused = BrokerError::PreviewScope("too long".into());
        assert!(writers_after(refused).is_err(), "a refusal fails the step");
    }

    /// The port's errors render exactly as the registry's do: a refused or
    /// failed step's message is unchanged by the move.
    #[test]
    fn a_schema_error_renders_as_the_registry_error_it_carries() {
        let refused = || airhouse::preview_sql::Refused("not a schema of preview k".into());
        assert_eq!(
            schema_error(RegistryError::Refused(refused())).to_string(),
            RegistryError::Refused(refused()).to_string()
        );
        let db = || sea_orm::DbErr::Custom("down".into());
        assert_eq!(
            schema_error(RegistryError::Db(db())).to_string(),
            RegistryError::Db(db()).to_string()
        );
        use oxy_previews::ddl::PreviewDdlError;
        let cases: [fn() -> PreviewDdlError; 3] = [
            || PreviewDdlError::AlreadyExists("a schema exists".into()),
            || PreviewDdlError::Backend("timed out".into()),
            || PreviewDdlError::Refused(airhouse::preview_sql::Refused("bad name".into())),
        ];
        for ddl in cases {
            assert_eq!(
                schema_error(RegistryError::Ddl(ddl())).to_string(),
                RegistryError::Ddl(ddl()).to_string()
            );
        }
    }
}
