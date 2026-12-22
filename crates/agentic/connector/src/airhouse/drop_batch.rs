//! Dropping many tables in one transaction, as one simple-query message.
//!
//! On a shared session `BEGIN` is refused ([`super::session_state`]), because
//! a transaction left open would reach the next requester. This one cannot be
//! left open: `BEGIN` and `COMMIT` travel in the same message, a failed
//! message is followed by `ROLLBACK`, and both run while the client's mutex is
//! held, on a task of their own so that a caller which gives up (a timeout, a
//! cancel) does not skip the `ROLLBACK`.
//!
//! One transaction because of what a drop costs on Airhouse: each DDL commit
//! makes the engine keep another copy of the catalog. Measured on a
//! 20,000-table tenant, 200 drops one statement at a time took 0.63 GB of
//! server memory to 16.8 GB in 87.6 s; the same 200 in one transaction took
//! 0.08 s and peaked near 1.4 GB.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio_postgres::Client;

use super::{airhouse_query_failed, quote_ident};
use crate::ConnectorError;

/// The message that drops `tables` of `schema`, every name quoted. `None` for
/// an empty list: there is nothing to send.
pub(super) fn sql(schema: &str, tables: &[String]) -> Option<String> {
    if tables.is_empty() {
        return None;
    }
    let schema = quote_ident(schema);
    let drops: String = tables
        .iter()
        .map(|table| format!("DROP TABLE IF EXISTS {schema}.{}; ", quote_ident(table)))
        .collect();
    Some(format!("BEGIN; {drops}COMMIT"))
}

/// Send `sql` (from [`sql`]). On any error the session is rolled back before
/// the mutex is released; a session that cannot be rolled back is marked dead,
/// so the pool replaces it.
pub(super) async fn run(
    client: Arc<tokio::sync::Mutex<Client>>,
    alive: Arc<AtomicBool>,
    sql: String,
) -> Result<(), ConnectorError> {
    let client = client.lock_owned().await;
    let sent = agentic_core::hub_task::spawn_with_hub(async move {
        let Err(error) = client.batch_execute(&sql).await else {
            return Ok(());
        };
        if let Err(rollback) = client.batch_execute("ROLLBACK").await {
            tracing::warn!("airhouse: rolling back a failed table drop failed: {rollback}");
            alive.store(false, Ordering::Release);
        }
        Err(ConnectorError::QueryFailed(airhouse_query_failed(
            &sql, &error,
        )))
    });
    sent.await
        .map_err(|e| ConnectorError::Other(format!("airhouse table drop task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::sql;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_drop_is_inside_one_transaction_and_every_name_is_quoted() {
        assert_eq!(
            sql("AIRLAYER", &names(&["a__1", "b\"; DROP TABLE x; --"])).as_deref(),
            Some(
                "BEGIN; DROP TABLE IF EXISTS \"AIRLAYER\".\"a__1\"; \
                 DROP TABLE IF EXISTS \"AIRLAYER\".\"b\"\"; DROP TABLE x; --\"; COMMIT"
            )
        );
    }

    #[test]
    fn an_empty_list_sends_nothing() {
        assert_eq!(sql("AIRLAYER", &[]), None);
    }
}
