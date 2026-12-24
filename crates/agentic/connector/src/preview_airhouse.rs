//! The Airhouse connector a workspace preview run sends everything through.
//!
//! A preview reads live tables and writes only its own schemas,
//! `preview_<key>__<live schema>`. Three fences keep its writes there: the
//! step's rewrite (`airhouse::preview_sql::rewrite`, run by the host), and the
//! two here, which see every statement whatever sent it — a rewritten step, an
//! agent's SQL, a semantic query:
//!
//! 1. **The verifier.** Every statement is checked by
//!    `preview_sql::verify_statements` before anything is sent; one statement
//!    writing outside the namespace refuses the whole batch. What is sent is
//!    the statement as verified, re-rendered from the checked tree.
//! 2. **The credential.** A batch that writes runs on a Writer scoped to
//!    exactly the preview schemas it writes (`AirhouseTokenBroker::
//!    mint_for_preview`), and Airhouse refuses any write outside that scope.
//!    An Airhouse older than 0.1.49 cannot confine one: the broker asks
//!    (`GET /admin/v1/capabilities`) before it mints a preview Writer, and
//!    refuses a Writer whose `write_schemas` echo is not exactly its scope, so
//!    on such an Airhouse preview writes stay held. A batch that only reads
//!    runs on a Reader.
//!
//! **React's reads** (`execute_query_read_only`, a staff dry run's agent
//! steps) are planned the same way, so they pass the same verifier and read
//! the same copies as the steps around them. A plan that writes or opens a
//! transaction is refused before any connection is asked for, and the rest
//! runs on [`Scope::ReadOnly`]: a Reader that asked for Airhouse's
//! `read_only` claim (#256) and was refused unless Airhouse echoed it
//! (`AirhouseTokenBroker::mint_read_only_for_preview`). `read_only_ready`
//! asks for that connection, so an Airhouse that withholds the claim refuses
//! react's start (`read_only_not_ready`) and the step runs on the FSM.
//!
//! Reads get the overlay (D6): a read of `S.t` goes to the preview's copy when
//! the run's [`ShadowMap`] has one, unless the run reads live only. The reads
//! inside a write (`INSERT … SELECT`) do not: a procedure step's SQL was
//! overlaid by `preview_sql::rewrite` before it got here.
//!
//! **A batch is one connection.** Its statements are sent in order on one
//! pooled connection. A batch with `BEGIN … COMMIT` holds its connection
//! alone, from identities only transactions use, so its transaction shares a
//! session with nothing else; a statement that fails inside it stops the
//! batch and rolls it back, and so does a caller that gives up mid-way. A
//! connection whose rollback fails, or does not answer in bounded time, is
//! poisoned (dropped from the pool), never handed out again. Every other batch
//! — reads, streams, autocommitted writes — shares its connection as the rest
//! of the Airhouse pool does, so a task can read while it drains a stream.
//!
//! Schema DDL (`CREATE`/`DROP SCHEMA`, dropping a relation for the TTL) is
//! refused here, even for the preview's own schemas: a schema is created only
//! after its registry row ([`PreviewSchemas::ensure_schema`], over
//! `previews::registry::ensure_schema`) and dropped only by the TTL sweep, and
//! `oxy_api_previews::ddl_airhouse::system_ddl` builds those fixed statements from
//! names the namespace owns and sends them on a system Writer. (Airhouse
//! would let the scoped Writer create one of its schemas, never drop one.)
//!
//! **Every trait method is stated** (`tests::every_trait_method_is_stated`):
//! a defaulted method on a wrapper answers without the wrapper deciding.

// `ConnectorError` is the `DatabaseConnector` trait's error; the helpers here
// return it unchanged rather than boxing it only to unbox it at the trait.
#![allow(clippy::result_large_err)]

mod backend;
mod batch;
mod ports;

use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use crate::{
    ArrowCapable, AsArrowConnector, ConnectorError, DatabaseConnector, ExecutionResult, SchemaInfo,
    SqlDialect, SqlTransaction, StringLiteral,
};
use agentic_core::result::{TypedRowStream, TypedValue};
use async_trait::async_trait;
use oxy_sql_rules::preview_sql::{PreviewNamespace, Refused, RewriteOptions, ShadowMap};
use uuid::Uuid;

pub use backend::{Hold, Lease, PreviewAirhouseBackend, Scope, Use};
pub use ports::{
    PipelineWriter, PreviewAirhousePorts, PreviewSchemaError, PreviewSchemas, SandboxRefusal,
    Writers,
};

use batch::{Call, Plan};

/// The connector for preview `ns` of `workspace_id`, on the Airhouse `ports`
/// names (the workspace's, `oxy_api_previews::airhouse_ports::
/// WorkspaceAirhouse`, or an in-process stand-in). `shadow` is the run's map, shared with the host that
/// updates it after each step; `opts` carries the workspace's DuckLake catalog
/// (a name qualified with any other catalog is refused; `None` refuses every
/// one) and the run's `read_live_only`.
pub fn connector_on(
    ports: &dyn PreviewAirhousePorts,
    workspace_id: Uuid,
    ns: PreviewNamespace,
    shadow: Arc<RwLock<ShadowMap>>,
    opts: RewriteOptions,
) -> Arc<dyn DatabaseConnector> {
    let backend = ports.backend(workspace_id, &ns);
    Arc::new(PreviewAirhouseConnector::new(ns, shadow, opts, backend))
}

pub struct PreviewAirhouseConnector {
    ns: PreviewNamespace,
    shadow: Arc<RwLock<ShadowMap>>,
    opts: RewriteOptions,
    backend: Arc<dyn PreviewAirhouseBackend>,
    /// The Reader's schema, fetched by `prepare_schema`.
    schema: OnceLock<SchemaInfo>,
}

impl PreviewAirhouseConnector {
    /// Over any backend: [`connector_on`] passes the one its ports name, a
    /// test or an in-process stand-in passes its own.
    pub fn new(
        ns: PreviewNamespace,
        shadow: Arc<RwLock<ShadowMap>>,
        opts: RewriteOptions,
        backend: Arc<dyn PreviewAirhouseBackend>,
    ) -> Self {
        Self {
            ns,
            shadow,
            opts,
            backend,
            schema: OnceLock::new(),
        }
    }

    /// Verify and overlay `sql` against the run's current shadow map. A
    /// refusal sends nothing.
    fn plan(&self, sql: &str) -> Result<Plan, ConnectorError> {
        let shadow = self.shadow.read().unwrap_or_else(PoisonError::into_inner);
        batch::plan(sql, &self.ns, &shadow, &self.opts).map_err(|r| refused(&self.ns, &r))
    }

    async fn run(
        &self,
        plan: Plan,
        call: Call<'_>,
    ) -> Result<Option<ExecutionResult>, ConnectorError> {
        let lease = self.backend.checkout(&plan.scope, plan.usage).await?;
        batch::run(lease, &plan.statements, call).await
    }

    async fn stream(&self, plan: Plan, untyped: bool) -> Result<TypedRowStream, ConnectorError> {
        if let Some(why) = batch::unstreamable(&plan.statements) {
            return Err(ConnectorError::Other(format!(
                "refused in workspace preview {}: {why}. Nothing was sent.",
                self.ns.key()
            )));
        }
        let lease = self.backend.checkout(&plan.scope, plan.usage).await?;
        batch::stream(lease, &plan.statements, untyped).await
    }
}

fn refused(ns: &PreviewNamespace, why: &Refused) -> ConnectorError {
    ConnectorError::Other(format!(
        "refused in workspace preview {}: {why}. Nothing was sent.",
        ns.key()
    ))
}

#[async_trait]
impl DatabaseConnector for PreviewAirhouseConnector {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::DuckDb
    }

    fn product_name(&self) -> &'static str {
        "Airhouse"
    }

    fn string_literal(&self) -> StringLiteral {
        self.dialect().string_literal()
    }

    async fn execute_query(
        &self,
        sql: &str,
        sample_limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        let plan = self.plan(sql)?;
        let result = self.run(plan, Call::Query(sample_limit)).await?;
        Ok(result.unwrap_or_else(ExecutionResult::empty))
    }

    /// The read-only path is [`Scope::ReadOnly`], a credential Airhouse
    /// confirmed may only read, behind this connector's verifier and overlay
    /// (module doc). Whether this Airhouse mints one is `read_only_ready`'s
    /// to say.
    fn supports_read_only(&self) -> bool {
        true
    }

    /// Verified and overlaid like every call; a write or a transaction is
    /// refused before anything is checked out, and the rest runs on the
    /// read-only credential.
    async fn execute_query_read_only(
        &self,
        sql: &str,
        sample_limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        let plan = batch::read_only(self.plan(sql)?).map_err(|r| refused(&self.ns, &r))?;
        let result = self.run(plan, Call::Query(sample_limit)).await?;
        Ok(result.unwrap_or_else(ExecutionResult::empty))
    }

    /// The probe is the checkout: a connection on the read-only credential,
    /// which the broker mints only when Airhouse echoed the claim. Its
    /// refusal (an Airhouse older than #256) is passed through.
    async fn read_only_ready(&self) -> Result<(), ConnectorError> {
        self.backend
            .checkout(&Scope::ReadOnly, Use::Shared)
            .await
            .map(drop)
    }

    async fn execute_query_full(&self, sql: &str) -> Result<TypedRowStream, ConnectorError> {
        let plan = self.plan(sql)?;
        self.stream(plan, false).await
    }

    async fn execute_query_full_untyped(
        &self,
        sql: &str,
    ) -> Result<TypedRowStream, ConnectorError> {
        let plan = self.plan(sql)?;
        self.stream(plan, true).await
    }

    async fn execute_query_first_row(
        &self,
        sql: &str,
    ) -> Result<Option<Vec<TypedValue>>, ConnectorError> {
        let plan = self.plan(sql)?;
        if let Some(why) = batch::unstreamable(&plan.statements) {
            return Err(ConnectorError::Other(format!(
                "refused in workspace preview {}: {why}. Nothing was sent.",
                self.ns.key()
            )));
        }
        let lease = self.backend.checkout(&plan.scope, plan.usage).await?;
        batch::first_row(lease, &plan.statements).await
    }

    /// A pinned session this connector could not verify statement by
    /// statement. A batch may carry its own `BEGIN … COMMIT` instead.
    async fn begin_transaction(&self) -> Result<Box<dyn SqlTransaction>, ConnectorError> {
        Err(ConnectorError::Other(format!(
            "refused in workspace preview {}: send BEGIN … COMMIT inside one batch instead of \
             opening a transaction. Nothing was sent.",
            self.ns.key()
        )))
    }

    /// A preview drops nothing.
    async fn drop_tables_in_one_transaction(
        &self,
        _schema: &str,
        _tables: &[String],
    ) -> Result<(), ConnectorError> {
        Err(ConnectorError::Other(
            "refused on a preview's Airhouse connection: a table drop. Nothing was sent.".into(),
        ))
    }

    async fn execute_statement(&self, sql: &str) -> Result<(), ConnectorError> {
        let plan = self.plan(sql)?;
        self.run(plan, Call::Statement).await.map(|_| ())
    }

    async fn execute_statement_tagged(&self, sql: &str, tag: &str) -> Result<(), ConnectorError> {
        let plan = self.plan(sql)?;
        self.run(plan, Call::Tagged(tag)).await.map(|_| ())
    }

    /// Fetch the schema once, on a Reader. The Airhouse connector reads its
    /// schema on its own `prepare_schema`, not when it connects, so that comes
    /// first.
    async fn prepare_schema(&self) -> Result<(), ConnectorError> {
        if self.schema.get().is_none() {
            let lease = self.backend.checkout(&Scope::Reader, Use::Shared).await?;
            lease.connector().prepare_schema().await?;
            let _ = self.schema.set(lease.connector().introspect_schema()?);
        }
        Ok(())
    }

    /// Before `prepare_schema` has succeeded this is an error, never an empty
    /// schema: "no tables" would tell an agent the warehouse is empty.
    fn introspect_schema(&self) -> Result<SchemaInfo, ConnectorError> {
        self.schema.get().cloned().ok_or_else(|| {
            ConnectorError::ConnectionError(
                "schema not prepared: call prepare_schema() before introspect_schema()".to_string(),
            )
        })
    }
}

impl ArrowCapable for PreviewAirhouseConnector {
    /// The Arrow path would run SQL on the inner connector unverified.
    fn as_arrow(&self) -> Option<&dyn AsArrowConnector> {
        None
    }
}
