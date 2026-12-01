//! The adapter for `oxy_cameras::ports::airhouse`: the camera fleet's sessions
//! to a workspace's Airhouse tenant, through `airhouse::tenant`.
//!
//! Each [`SessionKind`] keeps the credentials, pool and lifetime it had when
//! the domain called the tenant client itself:
//!
//! | kind | role | audited as | TTL | connection |
//! | --- | --- | --- | --- | --- |
//! | `Ingest` | Writer | `EdgeIngest` | ingest | persistent, serving pool |
//! | `Reads` | Reader | `ComplianceReportsRead` | read | persistent, analytics pool |
//! | `Retention` | Writer | `Scheduler` | ingest | one-shot |
//! | `Schema` | Admin | `EdgeIngest` | ingest | one-shot |
//!
//! The persistent ones are the registry's reused per-tenant clients (one
//! server-side DuckDB session per `(workspace, role, purpose)`), which is what
//! keeps edge ingest from churning a session per POST. A statement's error is
//! rendered here with `pg_error_text` (SQLSTATE, message, hint; no `DETAIL`,
//! which can carry row values), so the domain only ever sees that text.

use std::sync::Arc;

use ::airhouse::tenant::{self, TenantClient, client};
use ::airhouse::{SystemPurpose, UserRole};
use async_trait::async_trait;
use oxy_cameras::ports::airhouse::{
    AirhouseError, AirhouseSession, CameraAirhouse, QueryError, SessionKind, SharedCameraAirhouse,
};
use tokio_postgres::SimpleQueryMessage;
use uuid::Uuid;

/// The camera fleet's Airhouse, configured from the process environment
/// (`AIRHOUSE_*`); unset reads as [`AirhouseError::Disabled`].
#[derive(Debug, Clone, Copy, Default)]
pub struct TenantAirhouse;

/// The port as `oxy-server` hands it to the routes and the camera loops.
pub fn shared() -> SharedCameraAirhouse {
    Arc::new(TenantAirhouse)
}

#[async_trait]
impl CameraAirhouse for TenantAirhouse {
    async fn open(
        &self,
        workspace_id: Uuid,
        kind: SessionKind,
    ) -> Result<Arc<dyn AirhouseSession>, AirhouseError> {
        let session: Arc<dyn AirhouseSession> = match kind {
            SessionKind::Ingest => Arc::new(Persistent(
                client::tenant_client(
                    workspace_id,
                    UserRole::Writer,
                    SystemPurpose::EdgeIngest,
                    tenant::ingest_ttl(),
                    client::Pool::Serving,
                )
                .await
                .map_err(error)?,
            )),
            SessionKind::Reads => Arc::new(Persistent(
                client::tenant_client(
                    workspace_id,
                    UserRole::Reader,
                    SystemPurpose::ComplianceReportsRead,
                    tenant::read_ttl(),
                    client::Pool::Analytics,
                )
                .await
                .map_err(error)?,
            )),
            SessionKind::Retention => Arc::new(OneShot(
                tenant::connect(
                    workspace_id,
                    UserRole::Writer,
                    SystemPurpose::Scheduler,
                    tenant::ingest_ttl(),
                )
                .await
                .map_err(error)?,
            )),
            SessionKind::Schema => Arc::new(OneShot(
                tenant::connect(
                    workspace_id,
                    UserRole::Admin,
                    SystemPurpose::EdgeIngest,
                    tenant::ingest_ttl(),
                )
                .await
                .map_err(error)?,
            )),
        };
        Ok(session)
    }

    fn insert_chunk_rows(&self) -> usize {
        tenant::insert_chunk_rows()
    }
}

/// A registry client, shared by every caller for its tenant.
struct Persistent(Arc<TenantClient>);

#[async_trait]
impl AirhouseSession for Persistent {
    async fn simple_query(&self, sql: &str) -> Result<Vec<SimpleQueryMessage>, QueryError> {
        self.0.simple_query(sql).await.map_err(query_error)
    }
}

/// A one-shot client, closed when the last holder drops it.
struct OneShot(tokio_postgres::Client);

#[async_trait]
impl AirhouseSession for OneShot {
    async fn simple_query(&self, sql: &str) -> Result<Vec<SimpleQueryMessage>, QueryError> {
        self.0.simple_query(sql).await.map_err(query_error)
    }
}

fn query_error(e: tokio_postgres::Error) -> QueryError {
    QueryError(tenant::pg_error_text(&e))
}

/// 1:1: the domain's error has the client's variants and text.
fn error(e: tenant::AirhouseError) -> AirhouseError {
    match e {
        tenant::AirhouseError::Disabled => AirhouseError::Disabled,
        tenant::AirhouseError::Mint(m) => AirhouseError::Mint(m),
        tenant::AirhouseError::Connect(m) => AirhouseError::Connect(m),
        tenant::AirhouseError::Ddl(m) => AirhouseError::Ddl(m),
        tenant::AirhouseError::Insert(m) => AirhouseError::Insert(m),
    }
}

#[cfg(test)]
#[path = "airhouse_tests.rs"]
mod tests;
