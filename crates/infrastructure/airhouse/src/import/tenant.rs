//! The workspace's tenant over pgwire: the production [`ImportSink`] and the
//! importer that mints its credential. Production loads files into a
//! workspace's Airhouse through [`TenantImporter`]; a test hands its own
//! [`WorkspaceImporter`] over an in-process DuckDB.

use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use tokio_postgres::{Client, NoTls, SimpleQueryMessage};
use uuid::Uuid;

use super::{ImportError, ImportFile, ImportOutcome, ImportSink, load};
use crate::admin::UserRole;
use crate::broker::{DEFAULT_INTERNAL_TTL, SystemPurpose};
use crate::ensure_tenant::ensure_tenant;

/// Loads files into a workspace's Airhouse. Production is [`TenantImporter`];
/// a test hands its own over an in-process DuckDB.
#[async_trait]
pub trait WorkspaceImporter: Send + Sync {
    /// `Ok` when a load into `workspace_id` can be attempted: the deployment
    /// has Airhouse and the workspace has a tenant, provisioned now if it had
    /// none. Checked before an upload's body is read, so a failure is reported
    /// before the bytes are sent.
    async fn ready(&self, workspace_id: Uuid) -> Result<(), ImportError>;
    async fn import(
        &self,
        workspace_id: Uuid,
        file: &ImportFile,
    ) -> Result<ImportOutcome, ImportError>;
}

/// The workspace's own tenant (provisioned first when missing), reached with
/// an Admin credential minted by the service-account broker for
/// [`SystemPurpose::FileImport`].
pub struct TenantImporter {
    db: DatabaseConnection,
}

impl TenantImporter {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

#[async_trait]
impl WorkspaceImporter for TenantImporter {
    async fn ready(&self, workspace_id: Uuid) -> Result<(), ImportError> {
        if crate::token_broker().is_none() || crate::wire_endpoint().is_none() {
            return Err(ImportError::NotConfigured);
        }
        ensure_tenant(&self.db, workspace_id).await?;
        Ok(())
    }

    async fn import(
        &self,
        workspace_id: Uuid,
        file: &ImportFile,
    ) -> Result<ImportOutcome, ImportError> {
        self.ready(workspace_id).await?;
        let broker = crate::token_broker().ok_or(ImportError::NotConfigured)?;
        let endpoint = crate::wire_endpoint().ok_or(ImportError::NotConfigured)?;
        let cred = broker
            .mint_for_system(
                workspace_id,
                SystemPurpose::FileImport,
                UserRole::Admin,
                DEFAULT_INTERNAL_TTL,
            )
            .await?;

        // NoTls, as `AirhouseConnector`: the wire endpoint is in-cluster only.
        let mut config = tokio_postgres::Config::new();
        config
            .host(&endpoint.host)
            .port(endpoint.port)
            .user(&cred.username)
            .password(&cred.password)
            .dbname(&cred.tenant);
        let (client, connection) = config.connect(NoTls).await.map_err(|e| {
            ImportError::Load(format!(
                "could not connect to {}:{}: {}",
                endpoint.host,
                endpoint.port,
                pg_text(&e)
            ))
        })?;
        let driver = tokio::spawn(async move {
            if let Err(e) = connection.await {
                tracing::warn!("Airhouse import connection ended: {e}");
            }
        });

        let outcome = load(&WireSink { client }, file).await;
        // The sink owned the client; it is dropped, so the driver ends.
        let _ = driver.await;
        if let Ok(outcome) = &outcome {
            tracing::info!(
                %workspace_id,
                table = %outcome.table,
                rows = outcome.rows,
                "Airhouse import: loaded a file"
            );
        }
        outcome
    }
}

struct WireSink {
    client: Client,
}

#[async_trait]
impl ImportSink for WireSink {
    async fn execute(&self, sql: &str) -> Result<(), String> {
        self.client
            .simple_query(sql)
            .await
            .map(|_| ())
            .map_err(|e| pg_text(&e))
    }

    async fn count(&self, sql: &str) -> Result<u64, String> {
        let messages = self
            .client
            .simple_query(sql)
            .await
            .map_err(|e| pg_text(&e))?;
        for message in messages {
            if let SimpleQueryMessage::Row(row) = message {
                return row
                    .get(0)
                    .unwrap_or("0")
                    .parse::<u64>()
                    .map_err(|e| format!("count did not parse: {e}"));
            }
        }
        Ok(0)
    }
}

/// The server's message with its SQLSTATE rather than `tokio_postgres`'s
/// "db error". `DETAIL` is left out: it can carry a row's values.
fn pg_text(e: &tokio_postgres::Error) -> String {
    match e.as_db_error() {
        Some(db) => format!("[{}] {}", db.code().code(), db.message()),
        None => e.to_string(),
    }
}
