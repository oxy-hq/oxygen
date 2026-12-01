//! The workspace's Airhouse tenant, as the camera fleet writes and reads it.
//!
//! The domain owns the `oxy_cam_*` schema and every statement it sends; what it
//! needs from infrastructure is a pgwire session to one tenant, of one of four
//! kinds. The tenant client (`airhouse::tenant`) sits beside this domain as
//! infrastructure, so it is reached through this port and never imported
//! (domain phase, wave D); the adapter is `oxy_api_cameras::airhouse`.
//!
//! The four kinds are separate on purpose, and the adapter keeps them so:
//! credentials, pool and lifetime differ (see [`SessionKind`]).

use std::sync::Arc;

use async_trait::async_trait;
use thiserror::Error;
use tokio_postgres::SimpleQueryMessage;
use uuid::Uuid;

/// Why a session could not be had, or a statement failed. Same variants and
/// text as the tenant client's own error, which the adapter maps 1:1, so
/// route bodies and logs read as before.
#[derive(Debug, Error)]
pub enum AirhouseError {
    /// Airhouse is not configured in this deployment. Readers answer empty;
    /// the routes answer 503.
    #[error("airhouse is not configured (env vars unset)")]
    Disabled,
    #[error("broker mint failed: {0}")]
    Mint(String),
    #[error("connect failed: {0}")]
    Connect(String),
    #[error("schema DDL failed: {0}")]
    Ddl(String),
    #[error("INSERT failed: {0}")]
    Insert(String),
}

/// A statement the server refused, or a transport failure, as the server's
/// reason: SQLSTATE, message and hint, bounded, with no `DETAIL` (which can
/// carry row values). The adapter renders it; the domain only reads the text.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
#[error("{0}")]
pub struct QueryError(pub String);

/// Which session a caller needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionKind {
    /// Edge ingest writes: Writer, persistent and reused per tenant, on the
    /// serving pool.
    Ingest,
    /// Dashboard and console reads: Reader, persistent, on the analytics
    /// pool when one is configured.
    Reads,
    /// The log-retention sweep's DELETEs: Writer, one-shot, so a slow delete
    /// never queues behind (or ahead of) live ingest.
    Retention,
    /// The `oxy_cam_*` DDL: Admin, one-shot, dropped after use.
    Schema,
}

/// A pgwire session to one tenant. Simple-query only: DuckLake speaks no
/// `$N` placeholders.
#[async_trait]
pub trait AirhouseSession: Send + Sync {
    async fn simple_query(&self, sql: &str) -> Result<Vec<SimpleQueryMessage>, QueryError>;
}

/// Opens sessions to a workspace's tenant.
#[async_trait]
pub trait CameraAirhouse: Send + Sync {
    async fn open(
        &self,
        workspace_id: Uuid,
        kind: SessionKind,
    ) -> Result<Arc<dyn AirhouseSession>, AirhouseError>;

    /// Most rows one INSERT may carry (`OXY_CAMERAS_AIRHOUSE_INSERT_CHUNK_ROWS`),
    /// read per write.
    fn insert_chunk_rows(&self) -> usize;
}

/// The port as the routes and the background loops hold it.
pub type SharedCameraAirhouse = Arc<dyn CameraAirhouse>;
