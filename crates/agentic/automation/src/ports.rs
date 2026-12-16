//! Driven ports: what an automation step calls and a crate above implements
//! (`internal-docs/backend-architecture.md`, "Crate tiers and depth").
//!
//! - [`OmniTopicQueries`], the `omni_query` step's one call: run a query
//!   against an Omni topic.
//! - [`LookerExploreQueries`], the `looker_query` step's one call: run an
//!   inline query against a Looker explore.
//! - [`RollupReads`], the `semantic_query` step's rollup tier: run the SQL a
//!   compiled `CompiledQuery::Preaggregation` carries against its Parquet.
//!   The engine is `agentic_connector::rollup` (out of
//!   `agentic_semantic::preagg` in domain R6), infrastructure as the vendor
//!   clients are, with its adapter in the same place.
//!
//! Both used to be direct calls to the vendor clients (`omni`, `oxy-looker`),
//! infrastructure crates beside this domain (domain phase, wave D). The traits
//! and their types are this crate's own words; the adapters, which build the
//! vendor client per call, live in the agentic composition
//! (`agentic_pipeline::bi_queries`). They reach a step through [`StepPorts`],
//! a required argument of [`crate::run_automation_step`], so no step can run
//! without them.
//!
//! What a step decides stays in [`crate::step_executor`]: parsing the task,
//! resolving the integration's credentials, the default row limit and the
//! shape of the step's output. An adapter only translates the vendor's answer.

use std::collections::HashMap;
use std::fmt;

use async_trait::async_trait;
use serde_json::Value;

/// The ports a step can call, handed to [`crate::run_automation_step`].
#[derive(Clone, Copy)]
pub struct StepPorts<'a> {
    /// Runs an `omni_query` step's query.
    pub omni: &'a dyn OmniTopicQueries,
    /// Runs a `looker_query` step's query.
    pub looker: &'a dyn LookerExploreQueries,
    /// Reads a `semantic_query` step's rollup.
    pub rollups: &'a dyn RollupReads,
}

// ── Rollups ─────────────────────────────────────────────────────────────────

/// Reads a pre-aggregated rollup: the `semantic_query` step's answer when the
/// compile resolved one (`CompiledQuery::Preaggregation`).
///
/// The answer is the rollup reader's JSON (`{ columns, rows, row_count,
/// truncated }`, rows keyed by column), which the step returns as its output
/// with `sql` and `is_preagg` added.
#[async_trait]
pub trait RollupReads: Send + Sync {
    async fn read_rollup(
        &self,
        preagg_sql: String,
        source: oxy_airlayer_compat::query::PreaggSource,
    ) -> Result<Value, RollupReadError>;
}

/// Why a rollup read did not answer. Each `Display` is the step's message
/// from before the port, byte for byte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RollupReadError {
    /// The blocking task the read runs on did not finish.
    Task(String),
    /// The read ran and failed (a missing Parquet, a DuckDB error).
    Read(String),
}

impl fmt::Display for RollupReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Task(e) => write!(f, "local Parquet execution task panicked: {e}"),
            Self::Read(e) => write!(f, "local Parquet execution failed: {e}"),
        }
    }
}

// ── Omni ────────────────────────────────────────────────────────────────────

/// Where an Omni integration lives and the key it is asked with, from the
/// workspace's integration config. Its `Debug` leaves the key out.
#[derive(Clone, PartialEq, Eq)]
pub struct OmniConnection {
    pub base_url: String,
    pub api_key: String,
    /// The workspace's egress tenant ([`crate::WorkspaceContext::egress_tenant`]):
    /// the workspace chose the Omni host, so calls to it count against this
    /// tenant's own circuit breaker. `None` when the host has none.
    pub egress_tenant: Option<uuid::Uuid>,
}

impl fmt::Debug for OmniConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OmniConnection")
            .field("base_url", &self.base_url)
            .field("api_key", &"<redacted>")
            .field("egress_tenant", &self.egress_tenant)
            .finish()
    }
}

/// A query against one Omni topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmniTopicQuery {
    pub topic: String,
    /// The fields to select. The step refuses an empty list before asking.
    pub fields: Vec<String>,
    pub limit: Option<u32>,
}

/// What Omni said about a query that ran.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OmniTopicAnswer {
    /// The SQL Omni generated, when its summary carries one.
    pub sql: Option<String>,
    /// The fields of the result, when its summary lists them. `None` (no
    /// list at all) is not `Some(vec![])` (an empty one): only `None` falls
    /// back to the fields the step asked for.
    pub fields: Option<Vec<String>>,
}

/// The stage of an Omni query that failed, each with the vendor's message.
/// Its `Display` is the step's error text, so every stage reads as it did
/// when the step called the client itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OmniQueryError {
    /// The client could not be built (a bad URL or key).
    Client(String),
    /// The query structure was refused before sending.
    QueryBuild(String),
    /// The request was refused before sending.
    RequestBuild(String),
    /// The query was sent and failed.
    Query(String),
}

impl fmt::Display for OmniQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Client(e) => write!(f, "omni client error: {e}"),
            Self::QueryBuild(e) => write!(f, "omni query build error: {e}"),
            Self::RequestBuild(e) => write!(f, "omni request build error: {e}"),
            Self::Query(e) => write!(f, "omni query failed: {e}"),
        }
    }
}

/// Runs a query against an Omni topic.
#[async_trait]
pub trait OmniTopicQueries: Send + Sync {
    /// Run `query` on the Omni instance `connection` names.
    async fn query_topic(
        &self,
        connection: OmniConnection,
        query: OmniTopicQuery,
    ) -> Result<OmniTopicAnswer, OmniQueryError>;
}

// ── Looker ──────────────────────────────────────────────────────────────────

/// Where a Looker integration lives and the API credentials it is asked
/// with, from the workspace's integration config. Its `Debug` leaves the
/// secret out.
#[derive(Clone, PartialEq, Eq)]
pub struct LookerConnection {
    pub base_url: String,
    pub client_id: String,
    pub client_secret: String,
}

impl fmt::Debug for LookerConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LookerConnection")
            .field("base_url", &self.base_url)
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .finish()
    }
}

/// An inline query against one Looker explore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookerExploreQuery {
    pub model: String,
    pub explore: String,
    /// The fields to select. The step refuses an empty list before asking.
    pub fields: Vec<String>,
    /// The row limit; the step has already applied its default.
    pub limit: i64,
}

/// The rows a Looker query returned, each keyed by field name.
pub type LookerRows = Vec<HashMap<String, Value>>;

/// The stage of a Looker query that failed, each with the vendor's message.
/// Its `Display` is the step's error text, as for [`OmniQueryError`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookerQueryError {
    /// The client could not be built.
    Client(String),
    /// The query was sent (or its login was) and failed.
    Query(String),
}

impl fmt::Display for LookerQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Client(e) => write!(f, "looker client error: {e}"),
            Self::Query(e) => write!(f, "looker query failed: {e}"),
        }
    }
}

/// Runs an inline query against a Looker explore.
#[async_trait]
pub trait LookerExploreQueries: Send + Sync {
    /// Run `query` on the Looker instance `connection` names.
    async fn query_explore(
        &self,
        connection: LookerConnection,
        query: LookerExploreQuery,
    ) -> Result<LookerRows, LookerQueryError>;
}

/// Ports for a test whose steps never query a BI tool: either call panics,
/// so a step that reaches one fails the test rather than passing quietly.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub(crate) struct Unreachable;

    #[async_trait]
    impl OmniTopicQueries for Unreachable {
        async fn query_topic(
            &self,
            _: OmniConnection,
            _: OmniTopicQuery,
        ) -> Result<OmniTopicAnswer, OmniQueryError> {
            unreachable!("this test runs no omni_query step")
        }
    }

    #[async_trait]
    impl LookerExploreQueries for Unreachable {
        async fn query_explore(
            &self,
            _: LookerConnection,
            _: LookerExploreQuery,
        ) -> Result<LookerRows, LookerQueryError> {
            unreachable!("this test runs no looker_query step")
        }
    }

    #[async_trait]
    impl RollupReads for Unreachable {
        async fn read_rollup(
            &self,
            _: String,
            _: oxy_airlayer_compat::query::PreaggSource,
        ) -> Result<Value, RollupReadError> {
            unreachable!("this test reads no rollup")
        }
    }

    pub(crate) fn unreachable_ports() -> StepPorts<'static> {
        StepPorts {
            omni: &Unreachable,
            looker: &Unreachable,
            rollups: &Unreachable,
        }
    }
}

#[cfg(test)]
mod rollup_read_error_tests {
    use super::RollupReadError;

    /// The step's two rollup failures read exactly as they did before the
    /// read moved behind the port: a failed step reports this text.
    #[test]
    fn each_failure_keeps_its_message() {
        assert_eq!(
            RollupReadError::Task("join error".into()).to_string(),
            "local Parquet execution task panicked: join error"
        );
        assert_eq!(
            RollupReadError::Read("runtime error: Parquet cache file not found: /x".into())
                .to_string(),
            "local Parquet execution failed: runtime error: Parquet cache file not found: /x"
        );
    }
}
