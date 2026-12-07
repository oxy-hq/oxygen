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
//! stops that.
//!
//! The drop can fail: a warehouse that ends in the middle of a cycle closes
//! the connection every build of that cycle would drop through. A table whose
//! drop failed, and one a build stopped on after it had sent its statements,
//! is remembered in [`crate::failed_drops`], and a later cycle of the same
//! workspace drops it. [`crate::leftover_tables`] sweeps what was left before
//! any of this existed, and what a process that dies before the drop still
//! leaves.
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
use uuid::Uuid;

/// How long the drop may take. A drop is a catalog write and is fast on every
/// engine; a warehouse that does not answer in this long leaves the table to
/// a later cycle (`crate::failed_drops`) rather than hold the rebuild's task.
const DROP_TIMEOUT: Duration = Duration::from_secs(60);

/// The table name airlayer gives one build of a rollup. It must match
/// `airlayer::engine::preagg::build_manifest_entry`; a unit test pins it
/// against the planner's own `ManifestEntry::table_name`.
pub(crate) fn built_table_name(view: &str, rollup_hash: &str, date_str: &str) -> String {
    format!("{view}__{rollup_hash}__{date_str}")
}

/// The builds in this process that hold one table.
#[derive(Default)]
struct Holders {
    /// How many builds may still read the table.
    count: usize,
    /// Whether any of them sent its build statements, so the table may exist.
    statements_sent: bool,
}

/// Builds in this process that may still read a table, by [`key`].
fn in_flight() -> &'static Mutex<HashMap<String, Holders>> {
    static IN_FLIGHT: OnceLock<Mutex<HashMap<String, Holders>>> = OnceLock::new();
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
        .is_some_and(|holders| holders.count > 0)
}

/// What releasing a claim found.
enum Released {
    /// Another build in this process still holds the table, or this claim was
    /// already released.
    NotLast,
    /// No build in this process holds the table any more.
    Last {
        /// Whether a holder sent its build statements, so the table may exist.
        statements_sent: bool,
    },
}

/// One build's claim on its table, taken before the CTAS. Released by
/// [`BuiltTable::finish`], or by `Drop` if the build stops before it gets
/// there (a failed or cancelled CTAS, an aborted task).
pub(crate) struct BuiltTable {
    key: String,
    workspace_id: Uuid,
    database: String,
    schema: String,
    table: String,
    released: bool,
}

impl BuiltTable {
    pub(crate) fn enter(workspace_id: Uuid, database: &str, schema: &str, table: &str) -> Self {
        let key = key(database, schema, table);
        let mut map = in_flight().lock().unwrap_or_else(|p| p.into_inner());
        map.entry(key.clone()).or_default().count += 1;
        Self {
            key,
            workspace_id,
            database: database.to_string(),
            schema: schema.to_string(),
            table: table.to_string(),
            released: false,
        }
    }

    /// The build is about to send its statements to the warehouse. From here
    /// the table may exist, so a build that stops without reaching
    /// [`BuiltTable::finish`] leaves a table to drop.
    pub(crate) fn mark_statements_sent(&self) {
        let mut map = in_flight().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(holders) = map.get_mut(&self.key) {
            holders.statements_sent = true;
        }
    }

    /// Release the claim, and say whether any other build in this process
    /// still holds the table.
    fn release(&mut self) -> Released {
        if self.released {
            return Released::NotLast;
        }
        self.released = true;
        let mut map = in_flight().lock().unwrap_or_else(|p| p.into_inner());
        let Some(holders) = map.get_mut(&self.key) else {
            return Released::Last {
                statements_sent: false,
            };
        };
        holders.count = holders.count.saturating_sub(1);
        if holders.count > 0 {
            return Released::NotLast;
        }
        let statements_sent = holders.statements_sent;
        map.remove(&self.key);
        Released::Last { statements_sent }
    }

    /// Keep the table for a later cycle of this workspace to drop.
    fn remember_failed_drop(&self) {
        crate::failed_drops::remember(self.workspace_id, &self.database, &self.schema, &self.table);
    }

    /// The build is over, whatever its outcome: drop the table unless another
    /// build in this process still needs it. `connector` is `None` when the
    /// build never reached the warehouse, so there is nothing to drop.
    ///
    /// Never fails the rebuild: a drop that errors or times out is logged, and
    /// the table is remembered for a later cycle of this workspace to drop
    /// ([`crate::failed_drops`]).
    pub(crate) async fn finish(mut self, connector: Option<&Arc<dyn DatabaseConnector>>) {
        let released = self.release();
        let Some(connector) = connector else {
            return;
        };
        let dialect = crate::rebuild::connector_to_airlayer_dialect(connector.dialect());
        let fq_table = dialect.qualify_table(&self.schema, &self.table);
        if matches!(released, Released::NotLast) {
            tracing::debug!(
                table = %fq_table,
                "preagg: another build in this process shares this rollup table; it drops it"
            );
            return;
        }
        if !drop_table(connector, &fq_table).await {
            self.remember_failed_drop();
        }
    }
}

impl Drop for BuiltTable {
    /// A build that stopped before [`BuiltTable::finish`]. When it had sent
    /// its statements the table may exist, and nothing else would drop it.
    fn drop(&mut self) {
        if let Released::Last {
            statements_sent: true,
        } = self.release()
        {
            self.remember_failed_drop();
        }
    }
}

/// `DROP TABLE IF EXISTS` through a connector, bounded by [`DROP_TIMEOUT`].
/// Logged either way; never an error. `false` when the table was not dropped:
/// what happens to it then is the caller's to decide.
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
                "preagg: could not drop the rollup's warehouse table"
            );
            false
        }
        Err(_) => {
            tracing::warn!(
                table = %fq_table,
                timeout_secs = DROP_TIMEOUT.as_secs(),
                "preagg: dropping the rollup's warehouse table timed out"
            );
            false
        }
    }
}
