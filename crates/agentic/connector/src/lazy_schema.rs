//! A connector's schema: read on first use, then kept for the connector's
//! life — and never an empty schema in place of a read that failed.
//!
//! Snowflake, BigQuery, MySQL and Domo used to read the catalog in `new`, and
//! Postgres on its first connect, so every connector build (or the first plain
//! query) paid for a catalog read and join-key detection that only the schema
//! consumers use: the analytics agent's `list_tables` / `describe_table` and
//! the schema browser. Those consumers call
//! [`DatabaseConnector::prepare_schema`] first, and that is where a connector
//! holding a [`LazySchema`] reads, once.
//!
//! Three rules, each tested below:
//!
//! - **Never empty on failure.** [`LazySchema::get`] before a successful read
//!   is an error — the last read's, or [`NOT_PREPARED`]. Snowflake, MySQL and
//!   Domo used to turn a failed read into an empty schema, which tells an
//!   agent the tables do not exist, so it stops looking.
//! - **Read once.** Concurrent preparers wait on one read rather than each
//!   running their own, and a read that succeeded is the answer for good.
//! - **A failure is not memoised.** The next `prepare` reads again, so one
//!   transient failure does not poison a long-lived connector.
//!
//! Airhouse reads through it too (`airhouse/schema.rs` is its read); ClickHouse
//! keeps its own cache with the same contract (`clickhouse.rs`).
//!
//! [`DatabaseConnector::prepare_schema`]: crate::DatabaseConnector::prepare_schema

use std::future::Future;
use std::sync::Mutex as StdMutex;

use tokio::sync::OnceCell;

use crate::{ConnectorError, SchemaInfo};

/// What [`LazySchema::get`] answers before any `prepare_schema` has run.
pub(crate) const NOT_PREPARED: &str =
    "schema not prepared: call prepare_schema() before introspect_schema()";

/// One connector's schema, read at most once successfully.
#[derive(Default)]
pub(crate) struct LazySchema {
    /// Set by the first successful [`Self::prepare`]; never unset.
    cell: OnceCell<SchemaInfo>,
    /// The last failed read, so [`Self::get`] can say why there is no
    /// schema. A fallback for an empty `cell`, never a veto over a full one.
    last_error: StdMutex<Option<ConnectorError>>,
}

impl LazySchema {
    /// Await `read` unless a read has already succeeded; otherwise drop it
    /// unpolled, so it does no I/O.
    ///
    /// `read` is the connector's catalog query plus join-key detection
    /// ([`crate::join_keys::detect_join_keys`], which is capped).
    pub(crate) async fn prepare(
        &self,
        read: impl Future<Output = Result<SchemaInfo, ConnectorError>>,
    ) -> Result<(), ConnectorError> {
        match self.cell.get_or_try_init(|| read).await {
            Ok(_) => Ok(()),
            Err(e) => {
                tracing::warn!("schema read failed ({e}); schema consumers will get this error");
                *self.last_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(duplicate(&e));
                Err(e)
            }
        }
    }

    /// The schema [`Self::prepare`] read, or the reason there is none.
    pub(crate) fn get(&self) -> Result<SchemaInfo, ConnectorError> {
        if let Some(info) = self.cell.get() {
            return Ok(info.clone());
        }
        match &*self.last_error.lock().unwrap_or_else(|p| p.into_inner()) {
            Some(e) => Err(duplicate(e)),
            None => Err(ConnectorError::ConnectionError(NOT_PREPARED.to_string())),
        }
    }
}

/// `ConnectorError` is not `Clone`; the recorded error is handed out again
/// variant for variant, so a caller branching on it sees what the read saw.
fn duplicate(e: &ConnectorError) -> ConnectorError {
    match e {
        ConnectorError::QueryFailed(d) => ConnectorError::QueryFailed(d.clone()),
        ConnectorError::ConnectionError(m) => ConnectorError::ConnectionError(m.clone()),
        ConnectorError::Other(m) => ConnectorError::Other(m.clone()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::{SchemaColumnInfo, SchemaTableInfo};

    fn one_table() -> SchemaInfo {
        SchemaInfo {
            tables: vec![SchemaTableInfo {
                name: "orders".to_string(),
                columns: vec![SchemaColumnInfo {
                    name: "id".to_string(),
                    data_type: "int".to_string(),
                    min: None,
                    max: None,
                    sample_values: vec![],
                }],
            }],
            join_keys: vec![],
        }
    }

    /// A read that counts itself when polled and answers `outcome`.
    fn counted(
        reads: &Arc<AtomicUsize>,
        outcome: Result<SchemaInfo, &'static str>,
    ) -> impl Future<Output = Result<SchemaInfo, ConnectorError>> {
        let reads = Arc::clone(reads);
        async move {
            reads.fetch_add(1, Ordering::SeqCst);
            outcome.map_err(|m| ConnectorError::ConnectionError(m.to_string()))
        }
    }

    /// Nothing read yet must be an error, never "no tables": an agent told the
    /// warehouse is empty stops looking.
    #[test]
    fn an_unprepared_schema_is_an_error_not_an_empty_schema() {
        let err = LazySchema::default()
            .get()
            .expect_err("an unprepared schema must not answer");
        assert!(err.to_string().contains(NOT_PREPARED), "got {err}");
    }

    /// A failed read is what `get` reports — the same variant — and it is not
    /// kept as the answer: the next prepare reads again.
    #[tokio::test]
    async fn a_failed_read_is_reported_and_read_again() {
        let schema = LazySchema::default();
        let reads = Arc::new(AtomicUsize::new(0));
        for attempt in 1..=2 {
            let err = schema
                .prepare(counted(&reads, Err("permission denied")))
                .await
                .expect_err("the read fails");
            assert!(err.to_string().contains("permission denied"), "{err}");
            let got = schema
                .get()
                .expect_err("a failed read is an error, not an empty schema");
            assert!(
                matches!(&got, ConnectorError::ConnectionError(m) if m == "permission denied"),
                "attempt {attempt}: {got}"
            );
        }
        assert_eq!(reads.load(Ordering::SeqCst), 2, "a failure is not memoised");
    }

    /// The first successful read is the answer for good: later prepares do
    /// not read again.
    #[tokio::test]
    async fn the_schema_is_read_once() {
        let schema = LazySchema::default();
        let reads = Arc::new(AtomicUsize::new(0));
        schema
            .prepare(counted(&reads, Ok(one_table())))
            .await
            .expect("reads");
        schema
            .prepare(counted(&reads, Err("would have failed")))
            .await
            .expect("already read, so nothing runs");
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(schema.get().expect("read").tables[0].name, "orders");
    }

    /// Concurrent preparers share one read.
    #[tokio::test]
    async fn concurrent_prepares_share_one_read() {
        let schema = Arc::new(LazySchema::default());
        let reads = Arc::new(AtomicUsize::new(0));
        let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let schema = Arc::clone(&schema);
            let reads = Arc::clone(&reads);
            let mut gate = gate_rx.clone();
            tasks.push(tokio::spawn(async move {
                schema
                    .prepare(async move {
                        reads.fetch_add(1, Ordering::SeqCst);
                        // Hold the read open until every task has queued.
                        let _ = gate.wait_for(|open| *open).await;
                        Ok(one_table())
                    })
                    .await
            }));
        }
        tokio::task::yield_now().await;
        gate_tx.send(true).expect("receivers are alive");
        for task in tasks {
            task.await.expect("joins").expect("prepares");
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }

    /// A recorded failure explains an empty cell, but never outlives a read
    /// that succeeded after it.
    #[tokio::test]
    async fn a_read_schema_wins_over_a_recorded_error() {
        let schema = LazySchema::default();
        let reads = Arc::new(AtomicUsize::new(0));
        let _ = schema.prepare(counted(&reads, Err("transient"))).await;
        schema
            .prepare(counted(&reads, Ok(one_table())))
            .await
            .expect("the retry reads");
        assert_eq!(schema.get().expect("read").tables.len(), 1);
    }

    /// An empty schema that was really read is a fine answer: the credential
    /// sees no tables.
    #[tokio::test]
    async fn an_empty_schema_that_was_read_answers() {
        let schema = LazySchema::default();
        let reads = Arc::new(AtomicUsize::new(0));
        schema
            .prepare(counted(&reads, Ok(SchemaInfo::default())))
            .await
            .expect("reads");
        assert!(schema.get().expect("read").tables.is_empty());
    }

    /// The last failure explains an empty cell… (from `airhouse/schema.rs`,
    /// #4755, when Airhouse moved onto this memo)
    #[test]
    fn a_recorded_failure_is_what_get_reports() {
        let schema = LazySchema::default();
        *schema.last_error.lock().unwrap() = Some(ConnectorError::ConnectionError(
            "airhouse schema introspection failed: permission denied".to_string(),
        ));
        let err = schema.get().expect_err("a failed read must not answer");
        assert!(err.to_string().contains("permission denied"), "got {err}");
    }

    /// …but never outlives a read that succeeded after it.
    #[test]
    fn a_set_schema_wins_over_a_recorded_error() {
        let schema = LazySchema::default();
        *schema.last_error.lock().unwrap() =
            Some(ConnectorError::ConnectionError("transient".to_string()));
        schema.cell.set(SchemaInfo::default()).unwrap();
        assert!(
            schema
                .get()
                .expect("a read schema answers")
                .tables
                .is_empty()
        );
    }
}
