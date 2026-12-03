//! The warehouse table a rollup build creates, and its removal once the build
//! is done with it.
//!
//! A rebuild's CTAS writes `{view}__{hash}__{stamp}` into the rollup schema,
//! the pull reads it once into a local Parquet, and nothing reads it again:
//! queries are served from that Parquet (this node's file or its S3 mirror,
//! `oxy_airlayer_compat::query::compile::PreaggSource`), never from the warehouse
//! table. oxy never calls airlayer's warehouse tier (`resolve_warehouse`) and
//! never reads the warehouse `__manifest`.
//!
//! Every build stamps a new name (the stamp is the cycle's start, to the
//! second), so a table left behind is one table leaked per rebuild: on a
//! scheduled refresh, and on every worker restart, whose builder-generation
//! sweep rebuilds every rollup. Dropping it here, when the build is over,
//! stops that. [`crate::leftover_tables`] sweeps what was left before this
//! existed, and what a crash between the CTAS and this drop still leaves.
//!
//! One name can be in use by two builds at once: two same-shape rollups of
//! one view hash identically and so share a table name within a cycle, and
//! two cycles for the same workspace that start in the same second stamp the
//! same name. The process-wide [`in_flight`] count keeps the first build to
//! finish from dropping the table the other is still about to pull. Two
//! PROCESSES colliding on one name in the same second are not covered; that
//! race already existed (each build's CTAS begins with `DROP TABLE IF EXISTS`
//! on the same name), and its cost is one failed rebuild, retried on the next
//! cycle, while the published Parquet keeps serving.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use agentic_core::connector::DatabaseConnector;

/// How long the drop may take. A drop is a catalog write and is fast on every
/// engine; a warehouse that does not answer in this long leaves the table to
/// the sweep rather than hold the rebuild's task.
const DROP_TIMEOUT: Duration = Duration::from_secs(60);

/// The table name airlayer gives one build of a rollup. It must match
/// `airlayer::engine::preagg::build_manifest_entry`; a unit test pins it
/// against the planner's own `ManifestEntry::table_name`.
pub(crate) fn built_table_name(view: &str, rollup_hash: &str, date_str: &str) -> String {
    format!("{view}__{rollup_hash}__{date_str}")
}

/// Builds in this process that may still read a table, by [`key`].
fn in_flight() -> &'static Mutex<HashMap<String, usize>> {
    static IN_FLIGHT: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(Default::default)
}

/// One table on one database: the database name, the schema and the bare
/// table name. A shared key between two workspaces on one warehouse only ever
/// skips a drop (the later build drops it), never adds one.
fn key(database: &str, schema: &str, table: &str) -> String {
    format!("{database}\u{0}{schema}\u{0}{table}")
}

/// Whether a build in this process may still read `table`. The sweep skips
/// such a table whatever its age.
pub(crate) fn is_in_flight(database: &str, schema: &str, table: &str) -> bool {
    let map = in_flight().lock().unwrap_or_else(|p| p.into_inner());
    map.get(&key(database, schema, table))
        .is_some_and(|count| *count > 0)
}

/// One build's claim on its table, taken before the CTAS. Released by
/// [`BuiltTable::finish`], or by `Drop` if the build is aborted (the table is
/// then the sweep's).
pub(crate) struct BuiltTable {
    key: String,
    schema: String,
    table: String,
    released: bool,
}

impl BuiltTable {
    pub(crate) fn enter(database: &str, schema: &str, table: &str) -> Self {
        let key = key(database, schema, table);
        let mut map = in_flight().lock().unwrap_or_else(|p| p.into_inner());
        *map.entry(key.clone()).or_default() += 1;
        Self {
            key,
            schema: schema.to_string(),
            table: table.to_string(),
            released: false,
        }
    }

    /// Release the claim. `true` when no other build in this process still
    /// holds the table, so this one may drop it.
    fn release(&mut self) -> bool {
        if self.released {
            return false;
        }
        self.released = true;
        let mut map = in_flight().lock().unwrap_or_else(|p| p.into_inner());
        let Some(count) = map.get_mut(&self.key) else {
            return true;
        };
        *count = count.saturating_sub(1);
        if *count == 0 {
            map.remove(&self.key);
            true
        } else {
            false
        }
    }

    /// The build is over, whatever its outcome: drop the table unless another
    /// build in this process still needs it. `connector` is `None` when the
    /// build never reached the warehouse, so there is nothing to drop.
    ///
    /// Never fails the rebuild: a drop that errors or times out is logged, and
    /// the table is left to [`crate::leftover_tables`] (Airhouse) or stays
    /// behind as before (other warehouses).
    pub(crate) async fn finish(mut self, connector: Option<&Arc<dyn DatabaseConnector>>) {
        let last = self.release();
        let Some(connector) = connector else {
            return;
        };
        let dialect = crate::rebuild::connector_to_airlayer_dialect(connector.dialect());
        let fq_table = dialect.qualify_table(&self.schema, &self.table);
        if !last {
            tracing::debug!(
                table = %fq_table,
                "preagg: another build in this process shares this rollup table; it drops it"
            );
            return;
        }
        drop_table(connector, &fq_table).await;
    }
}

impl Drop for BuiltTable {
    fn drop(&mut self) {
        self.release();
    }
}

/// `DROP TABLE IF EXISTS` through the connector the build wrote with, bounded
/// by [`DROP_TIMEOUT`]. Logged either way; never an error.
pub(crate) async fn drop_table(connector: &Arc<dyn DatabaseConnector>, fq_table: &str) -> bool {
    let sql = format!("DROP TABLE IF EXISTS {fq_table}");
    match tokio::time::timeout(DROP_TIMEOUT, connector.execute_statement(&sql)).await {
        Ok(Ok(())) => {
            tracing::info!(table = %fq_table, "preagg: dropped the rollup's warehouse table");
            true
        }
        Ok(Err(e)) => {
            tracing::warn!(
                table = %fq_table,
                error = %e,
                "preagg: could not drop the rollup's warehouse table; it is left behind"
            );
            false
        }
        Err(_) => {
            tracing::warn!(
                table = %fq_table,
                timeout_secs = DROP_TIMEOUT.as_secs(),
                "preagg: dropping the rollup's warehouse table timed out; it is left behind"
            );
            false
        }
    }
}
