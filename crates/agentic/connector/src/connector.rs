//! The connector contract, at its old path, plus the Arrow extension.
//!
//! The [`DatabaseConnector`] trait and every type it names moved to
//! `agentic_core::connector` (domain wave R3), so a domain that only uses a
//! connector depends on the kernel, not on this crate's drivers. Everything
//! there is re-exported here, so `agentic_connector::connector::*` and the
//! crate-root re-exports keep resolving.
//!
//! The Arrow extension stays here: the kernel takes no `arrow`. It is reached
//! through [`ArrowCapable`], implemented by each connector type, not through a
//! method on the contract.

pub use agentic_core::connector::*;

// ── Arrow extension ─────────────────────────────────────────────────────────

/// Opt-in Arrow zero-copy extension for backends whose drivers natively produce
/// Arrow record batches.
///
/// Consumers who need typed Parquet (e.g. the Dev Portal SQL IDE) first check
/// [`ArrowCapable::as_arrow`]; if it returns `Some`, they can pipe batches
/// directly to a Parquet writer without the row → Arrow conversion that
/// [`DatabaseConnector::execute_query_full`] would otherwise require.
///
/// Only compiled under the `arrow` feature so row-based backends (Postgres,
/// MySQL, DOMO) don't pull in `arrow` transitively.
#[cfg(feature = "arrow")]
#[async_trait::async_trait]
pub trait AsArrowConnector: Send + Sync {
    /// Execute `sql` and stream the full result as Arrow `RecordBatch`es.
    async fn execute_query_arrow(&self, sql: &str) -> Result<ArrowQueryStream, ConnectorError>;
}

/// Where a connector says whether it has the Arrow path.
///
/// Was `DatabaseConnector::as_arrow` until the contract moved to the kernel,
/// which names no Arrow type. Backends whose drivers natively produce Arrow
/// (`DuckDbConnector`, `SnowflakeConnector`) answer `Some(self)`. A wrapper
/// that guards SQL answers `None`, because the Arrow path would run SQL on its
/// inner connector unguarded. No default: every implementor says which.
#[cfg(feature = "arrow")]
pub trait ArrowCapable {
    /// The Arrow path, or `None`; the caller then falls back to
    /// [`DatabaseConnector::execute_query_full`].
    fn as_arrow(&self) -> Option<&dyn AsArrowConnector>;
}

/// Full, strongly-typed query result as a stream of Arrow `RecordBatch`es.
///
/// Returned from [`AsArrowConnector::execute_query_arrow`]. The `'static`
/// bound on the stream makes it easy to forward through tokio tasks and HTTP
/// handlers without lifetime plumbing.
#[cfg(feature = "arrow")]
pub struct ArrowQueryStream {
    /// Arrow schema for every batch in the stream.
    pub schema: arrow::datatypes::SchemaRef,
    /// Stream of record batches preserving input row order.
    pub batches:
        futures::stream::BoxStream<'static, Result<arrow::array::RecordBatch, ConnectorError>>,
}
