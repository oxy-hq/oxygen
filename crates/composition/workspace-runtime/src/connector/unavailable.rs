//! The managed Airhouse, when its read-only connection could not be opened.

use agentic_connector::{ConnectorError, DatabaseConnector, ExecutionResult, SqlDialect};

/// Answers every call with why the connection failed. It has a read-only path,
/// so a react run reads this as a database that is down (its readiness check
/// fails with a connection error), not as an unsupported kind.
pub(super) struct Unavailable {
    cause: String,
}

impl Unavailable {
    pub(super) fn new(cause: String) -> Self {
        Self { cause }
    }

    fn error(&self) -> ConnectorError {
        ConnectorError::ConnectionError(self.cause.clone())
    }
}

#[async_trait::async_trait]
impl DatabaseConnector for Unavailable {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::DuckDb
    }

    fn product_name(&self) -> &'static str {
        "Airhouse"
    }

    async fn execute_query(&self, _: &str, _: u64) -> Result<ExecutionResult, ConnectorError> {
        Err(self.error())
    }

    async fn execute_statement_tagged(&self, _: &str, _: &str) -> Result<(), ConnectorError> {
        Err(self.error())
    }

    fn supports_read_only(&self) -> bool {
        true
    }

    async fn execute_query_read_only(
        &self,
        _: &str,
        _: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        Err(self.error())
    }

    async fn read_only_ready(&self) -> Result<(), ConnectorError> {
        Err(self.error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What keeps a blip from reading as "isn't supported yet": a read-only
    /// path, and a check that fails with a connection error rather than a
    /// verdict.
    #[tokio::test]
    async fn an_airhouse_that_is_down_reads_as_down_not_as_unsupported() {
        let down = Unavailable::new("mint timed out".into());
        assert!(down.supports_read_only());
        for answer in [
            down.read_only_ready().await,
            down.execute_query_read_only("SELECT 1", 1).await.map(drop),
            down.execute_query("SELECT 1", 1).await.map(drop),
            down.execute_statement_tagged("SELECT 1", "tag").await,
        ] {
            assert!(
                matches!(&answer, Err(ConnectorError::ConnectionError(m)) if m == "mint timed out"),
                "{answer:?}"
            );
        }
    }
}
