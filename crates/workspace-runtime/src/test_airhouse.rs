//! **Tests only.** This crate's own stand-in for the preview Airhouse port
//! ([`crate::preview_airhouse::PreviewAirhousePorts`]): batches on one
//! in-process DuckDB connection, schemas made through the real previews
//! registry and its DuckDB DDL (`oxy-previews`, a dev-dependency here), and the
//! "can this Airhouse confine a Writer?" answers a test picks.
//!
//! The public stand-in the platform integration tests drive, and the
//! production port, are `oxy-api-previews`' (`airhouse_duckdb`,
//! `airhouse_ports`) since depth E4 (2026-11-29): this crate defines the port
//! and may not depend on `oxy-previews` outside its tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agentic_connector::{ConnectorError, DatabaseConnector, DuckDbConnector};
use agentic_runtime::preview_sample::SandboxSource;
use airhouse::preview_sql::PreviewNamespace;
use async_trait::async_trait;
use oxy_previews::ddl_duckdb::DuckDbPreviewDdl;
use oxy_previews::registry::{self, RegistryError};
use oxy_previews::sources::{SourceRequestError, check_sandbox};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use agentic_connector::preview_airhouse::{
    Lease, PipelineWriter, PreviewAirhouseBackend, PreviewAirhousePorts, PreviewSchemaError,
    PreviewSchemas, SandboxRefusal, Scope, Use, Writers,
};

/// What the workspace's Airhouse answers on a deployment without one.
pub(crate) const NOT_CONFIGURED: &str = "Airhouse is not configured on this deployment";

pub(crate) struct TestAirhouse {
    ddl: Arc<Mutex<duckdb::Connection>>,
    connector: Arc<dyn DatabaseConnector>,
    writers: Writers,
    /// Writer checkouts still to fail (a connection that drops), then none.
    failing_writes: Arc<AtomicUsize>,
    /// Whether a read-only checkout fails, as the broker refuses a Reader
    /// Airhouse minted without the `read_only` echo (older than #256).
    withhold_read_only: bool,
}

impl TestAirhouse {
    /// An Airhouse that confines preview Writers, over the database `conn` is
    /// open on.
    pub(crate) fn new(conn: Arc<Mutex<duckdb::Connection>>) -> Result<Self, String> {
        Self::answering(conn, Writers::Confined)
    }

    /// A deployment with no Airhouse: every preview write stays held.
    pub(crate) fn unconfigured() -> Arc<dyn PreviewAirhousePorts> {
        let conn = Arc::new(Mutex::new(
            duckdb::Connection::open_in_memory().expect("in-memory duckdb"),
        ));
        Arc::new(
            Self::answering(conn, Writers::Unavailable(NOT_CONFIGURED.into())).expect("stand-in"),
        )
    }

    fn answering(conn: Arc<Mutex<duckdb::Connection>>, writers: Writers) -> Result<Self, String> {
        let batches = conn
            .lock()
            .map_err(|_| "duckdb connection poisoned".to_string())?
            .try_clone()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            ddl: conn,
            connector: Arc::new(DuckDbConnector::new(batches)),
            writers,
            failing_writes: Arc::new(AtomicUsize::new(0)),
            withhold_read_only: false,
        })
    }

    /// The next `n` Writer checkouts fail before anything is sent, as a
    /// dropped connection would.
    pub(crate) fn with_failing_writes(self, n: usize) -> Self {
        self.failing_writes.store(n, Ordering::SeqCst);
        self
    }

    /// Like an Airhouse older than #256: it mints no read-only Reader, so
    /// react's readiness probe on the preview connector fails.
    pub(crate) fn withholding_read_only(mut self) -> Self {
        self.withhold_read_only = true;
        self
    }

    pub(crate) fn shared(self) -> Arc<dyn PreviewAirhousePorts> {
        Arc::new(self)
    }
}

/// Every batch on the one connection.
struct Batches {
    conn: Arc<dyn DatabaseConnector>,
    failing_writes: Arc<AtomicUsize>,
    withhold_read_only: bool,
}

/// What a read-only checkout answers where the stand-in withholds the claim.
pub(crate) const READ_ONLY_WITHHELD: &str =
    "this Airhouse does not mint read-only credentials (stand-in for one older than #256)";

#[async_trait]
impl PreviewAirhouseBackend for Batches {
    async fn checkout(&self, scope: &Scope, _usage: Use) -> Result<Lease, ConnectorError> {
        if self.withhold_read_only && *scope == Scope::ReadOnly {
            return Err(ConnectorError::ConnectionError(READ_ONLY_WITHHELD.into()));
        }
        let fail = matches!(scope, Scope::Writer(_))
            && self
                .failing_writes
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok();
        if fail {
            return Err(ConnectorError::ConnectionError(
                "stand-in: the Writer's connection dropped".into(),
            ));
        }
        Ok(Lease::new(Arc::clone(&self.conn)))
    }
}

/// One preview's schemas through the real registry, on the DuckDB DDL.
struct Schemas {
    workspace_id: Uuid,
    ns: PreviewNamespace,
    ddl: DuckDbPreviewDdl,
}

#[async_trait]
impl PreviewSchemas for Schemas {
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
        .map_err(|e| match e {
            RegistryError::Refused(r) => PreviewSchemaError::Refused(r),
            RegistryError::Db(e) => PreviewSchemaError::Db(e.to_string()),
            RegistryError::Ddl(e) => PreviewSchemaError::Ddl(e.to_string()),
        })
    }
}

#[async_trait]
impl PreviewAirhousePorts for TestAirhouse {
    fn backend(
        &self,
        _workspace_id: Uuid,
        _ns: &PreviewNamespace,
    ) -> Arc<dyn PreviewAirhouseBackend> {
        Arc::new(Batches {
            conn: Arc::clone(&self.connector),
            failing_writes: Arc::clone(&self.failing_writes),
            withhold_read_only: self.withhold_read_only,
        })
    }

    fn schemas(&self, workspace_id: Uuid, ns: &PreviewNamespace) -> Arc<dyn PreviewSchemas> {
        Arc::new(Schemas {
            workspace_id,
            ns: ns.clone(),
            ddl: DuckDbPreviewDdl::new(Arc::clone(&self.ddl), ns.clone()),
        })
    }

    async fn check_sandbox(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        sandbox: &SandboxSource,
    ) -> Result<(), SandboxRefusal> {
        check_sandbox(db, workspace_id, sandbox)
            .await
            .map_err(|e| match e {
                SourceRequestError::Internal(e) => SandboxRefusal::Internal(e),
                refused => SandboxRefusal::Refused(refused.to_string()),
            })
    }

    async fn deployment_writers(&self) -> Result<Writers, String> {
        Ok(self.writers.clone())
    }

    async fn confine_writer(
        &self,
        _workspace_id: Uuid,
        _ns: &PreviewNamespace,
        _schemas: &[String],
    ) -> Result<Writers, String> {
        Ok(self.writers.clone())
    }

    fn catalog(&self) -> Option<String> {
        None
    }

    async fn pipeline_writer(
        &self,
        _workspace_id: Uuid,
        _ns: &PreviewNamespace,
        _schemas: &[String],
    ) -> Result<PipelineWriter, String> {
        Ok(PipelineWriter::Unavailable(
            "this Airhouse lands no Airway samples".into(),
        ))
    }
}
