//! The workspace SQL port (domain S3-1, DOMAIN-DESIGN §19.2): what a surface
//! connects to one of the workspace's configured databases through, without
//! naming `oxy-workspace-runtime`.
//!
//! Every type here is kernel vocabulary: the workspace source the database is
//! resolved from (`oxy-config`), the caller's workspace role (`entity`) and the
//! connector the call returns (`agentic-core`). What the connect draws on (the
//! process's Airhouse budget and local DuckDB pool) is the implementation's,
//! not the caller's, so a surface no longer carries those ports.
//!
//! One production implementation, `oxy-server`'s `WorkspaceSqlAdapter`
//! (`crates/server/src/workspace_sql.rs`), over the workspace runtime's
//! connector builder and Dev Portal SQL execute (`sql_exec`, `sql_http`). A
//! surface takes it as a required field of its state.
//!
//! The execute's HTTP types ([`SQLParams`], [`ResultFormat`],
//! [`SemanticQueryResponse`], [`SqlErrorResponse`]) are the wire shapes of
//! `POST /{workspace_id}/sql/query`, field for field and doc for doc the
//! workspace runtime's (domain S3-3d). Both exist until the runtime is
//! re-tiered (S3-7): while it is a domain crate it may not name this one, so
//! the adapter translates between the two and the runtime's copies go then.

use std::sync::Arc;

use agentic_core::connector::{ConnectorError, DatabaseConnector};
use async_trait::async_trait;
use axum::extract;
use axum::http::StatusCode;
use entity::workspace_members::WorkspaceRole;
use oxy_config::model::ConnectionOverrides;
use oxy_config::session_filters::SessionFilters;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// Who is connecting: the subject an Airhouse-managed database mints a role
/// for, and that subject's workspace role. `None` for a system caller.
#[derive(Debug, Clone, Default)]
pub struct SqlCaller {
    pub subject: Option<Uuid>,
    pub role: Option<WorkspaceRole>,
}

impl SqlCaller {
    /// A signed-in user with their effective workspace role.
    pub fn user(subject: Uuid, role: WorkspaceRole) -> Self {
        Self {
            subject: Some(subject),
            role: Some(role),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, ToSchema, Default)]
#[serde(rename_all = "lowercase")]
pub enum ResultFormat {
    Parquet,
    #[default]
    Json,
}

/// NAMED EXPLICITLY, because `oxy-api-custom-apps`' `data_plane::semantic_query` defines a DIFFERENT
/// type with the same Rust ident. utoipa derives a component name from the
/// ident alone, so without `as = ...` the two collapse into one
/// `SemanticQueryResponse` schema and whichever registers last wins — handing
/// a caller of `oxyc schema` the wrong body shape for the other endpoint, with
/// nothing anywhere saying so.
#[derive(Serialize, ToSchema)]
#[schema(as = SqlQueryResponse)]
#[serde(untagged)]
pub enum SemanticQueryResponse {
    Json(Vec<Vec<String>>),
    Parquet {
        file_name: String,
        is_preagg: bool,
        execution_time_ms: u64,
        /// `true` when the result hit the ad-hoc row cap (`IDE_MAX_ROWS`) and
        /// more rows exist in the warehouse. The IDE surfaces this so users
        /// know they're seeing a capped view, not the full result.
        #[serde(default)]
        truncated: bool,
    },
}

#[derive(Serialize, Deserialize, Clone, ToSchema)]
pub struct SQLParams {
    pub sql: String,
    pub database: String,

    #[serde(default)]
    pub filters: Option<SessionFilters>,

    #[serde(default)]
    #[schema(value_type = Object)]
    pub connections: Option<ConnectionOverrides>,

    #[serde(default)]
    pub result_format: Option<ResultFormat>,

    /// Skip airhouse's per-query `DESCRIBE` round-trip and return every column
    /// as text (the connector's `execute_query_full_untyped` path). The
    /// world-model dashboard sets this — its tiles already `::VARCHAR`-cast
    /// every column, so the DESCRIBE is pure overhead. Defaults to false (typed
    /// path). Mirrors the `untyped` flag on the public `/query` route
    /// (`oxy-api-custom-apps`' `data_plane::query::run_sql_query`).
    #[serde(default)]
    pub untyped: bool,
}

/// Structured error body returned by the SQL execute endpoints.
///
/// `message` is always populated. The remaining fields are surfaced when the
/// underlying connector returned a `ConnectorError::QueryFailed` whose driver
/// exposes vendor metadata (Postgres SQLSTATE / DETAIL / HINT / POSITION). The
/// IDE renders these as a structured block; older clients can keep displaying
/// `message` alone.
#[derive(Serialize, ToSchema)]
pub struct SqlErrorResponse {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
    /// The SQL the connector reported as failing. May differ from the input
    /// (e.g. agentic temp-table wrapping); kept here so the IDE can highlight
    /// the right span when `position` is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
}

/// Why [`WorkspaceSql::run`] failed, with the connector's structure kept: the
/// workspace runtime's `sql_exec::SqlExecuteError`, variant for variant.
#[derive(Debug)]
pub enum SqlExecuteError {
    Connector(ConnectorError),
    Other(OxyError),
}

impl SqlExecuteError {
    pub fn debug_string(&self) -> String {
        match self {
            Self::Connector(e) => format!("{e:?}"),
            Self::Other(e) => format!("{e:?}"),
        }
    }
}

/// A failed execute as the SQL endpoints answer it: the status (`400` for a
/// query that is wrong, `502` for a warehouse that is down, `409` for a
/// statement a workspace preview held, `500` otherwise) and the body.
pub type SqlFailure = (StatusCode, extract::Json<SqlErrorResponse>);

/// Connects to the workspace's configured databases.
#[async_trait]
pub trait WorkspaceSql: Send + Sync {
    /// A connector to `database`, as `source` configures it, for `caller`.
    ///
    /// Inside a workspace-preview request the connector is held (reads are
    /// sent, writes refused), exactly as the workspace runtime's
    /// `connector::build_connector_for_db` holds it.
    async fn connect(
        &self,
        source: &dyn WorkspaceSource,
        database: &str,
        caller: SqlCaller,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError>;

    /// Run `params` for `user_id` with `role`, as the Dev Portal's
    /// `POST /{workspace_id}/sql/query` does: connected as [`Self::connect`]
    /// connects, capped at the ad-hoc row limit, the result as JSON rows or a
    /// Parquet file, and a failure shaped into its status and body.
    async fn execute(
        &self,
        source: &dyn WorkspaceSource,
        user_id: Uuid,
        role: WorkspaceRole,
        params: &SQLParams,
    ) -> Result<SemanticQueryResponse, SqlFailure>;

    /// [`Self::execute`] with the failure unshaped: for a caller that reads
    /// rows rather than answering HTTP.
    async fn run(
        &self,
        source: &dyn WorkspaceSource,
        user_id: Uuid,
        role: WorkspaceRole,
        params: &SQLParams,
    ) -> Result<SemanticQueryResponse, SqlExecuteError>;

    /// The data rows (the header row dropped) `sql` returns on `connector`,
    /// or none when it fails (logged): for a handler that runs several
    /// queries over one connector.
    async fn rows(&self, connector: &Arc<dyn DatabaseConnector>, sql: &str) -> Vec<Vec<String>>;
}
