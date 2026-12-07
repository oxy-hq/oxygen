//! Rollup tables a build could not drop, and the retry that drops them.
//!
//! A build drops its warehouse table when it is done with it
//! ([`crate::built_table`]), on the connection it built with, once. When the
//! warehouse ends in the middle of a cycle that connection is closed, so every
//! build of the cycle fails its drop at the same moment. On staging, over 30
//! hours to 2026-12-06, that was 163 tables in 9 moments, each one the shared
//! Airhouse analytics data plane being OOM-killed or rolled out. Nothing
//! dropped them afterwards: the sweep that would ([`crate::leftover_tables`])
//! is off, and one tenant had collected about 24,000.
//!
//! Two kinds of table are remembered here:
//!
//! - one whose drop failed or timed out;
//! - one whose build stopped after it had sent its statements (the CTAS ran,
//!   then a later statement failed, or the phase ran out of time or was
//!   cancelled). No drop was attempted for it at all.
//!
//! The next untargeted cycle of the same workspace in this process drops them
//! before its rebuilds ([`retry_workspace`]), through a connector it asks for
//! then, so a warehouse that has come back is reached on a new connection.
//! The statement is the build's own `DROP TABLE IF EXISTS`, of a name only
//! that build made, so unlike the sweep it needs no listing and runs on every
//! warehouse.
//!
//! **In memory only.** A worker that restarts forgets its list, and those
//! tables are left for the sweep, as every failed drop was before this.
//!
//! Bounds: a table is tried [`MAX_ATTEMPTS`] times, then forgotten with a
//! warning. The first failed drop on a database ends that database's retry
//! for the cycle (the warehouse is probably still away), so one cycle costs a
//! warehouse that is away one statement. A cycle drops at most
//! [`MAX_DROPS_PER_CYCLE`] tables and spends at most [`RETRY_TIMEOUT`]
//! starting drops, and the cycle's cancel stops it between drops. The list
//! holds at most [`MAX_REMEMBERED`] tables for the whole process; past that
//! the oldest is forgotten.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use agentic_core::connector::DatabaseConnector;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::cycle::{CycleHost, PreaggCycleRequest};
use crate::worker_config::PreaggWorkerConfig;

/// How many times a remembered table's drop is tried before it is forgotten.
pub(crate) const MAX_ATTEMPTS: u32 = 5;

/// How many tables the process remembers, across workspaces.
pub(crate) const MAX_REMEMBERED: usize = 5_000;

/// How many remembered tables one cycle drops.
pub(crate) const MAX_DROPS_PER_CYCLE: usize = 200;

/// How long one cycle may go on starting drops. Each drop has its own limit
/// (`built_table::DROP_TIMEOUT`).
const RETRY_TIMEOUT: Duration = Duration::from_secs(2 * 60);

/// One table to drop: which workspace's build made it, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FailedDrop {
    pub(crate) workspace_id: Uuid,
    pub(crate) database: String,
    pub(crate) schema: String,
    pub(crate) table: String,
    /// Retries that failed so far. The build's own failed drop is not counted.
    pub(crate) attempts: u32,
}

impl FailedDrop {
    fn is(&self, other: &FailedDrop) -> bool {
        self.workspace_id == other.workspace_id
            && self.database == other.database
            && self.schema == other.schema
            && self.table == other.table
    }
}

/// The tables to drop, oldest first.
#[derive(Default)]
pub(crate) struct FailedDrops {
    tables: VecDeque<FailedDrop>,
}

impl FailedDrops {
    /// Add `table`, unless it is already there. Returns the table that was
    /// forgotten to make room, when the list was full.
    pub(crate) fn remember(&mut self, table: FailedDrop) -> Option<FailedDrop> {
        if self.tables.iter().any(|known| known.is(&table)) {
            return None;
        }
        self.tables.push_back(table);
        if self.tables.len() > MAX_REMEMBERED {
            self.tables.pop_front()
        } else {
            None
        }
    }

    /// `workspace_id`'s tables, oldest first.
    pub(crate) fn of_workspace(&self, workspace_id: Uuid) -> Vec<FailedDrop> {
        self.tables
            .iter()
            .filter(|table| table.workspace_id == workspace_id)
            .cloned()
            .collect()
    }

    /// The table is gone, or is not this list's to drop any more.
    pub(crate) fn forget(&mut self, table: &FailedDrop) {
        self.tables.retain(|known| !known.is(table));
    }

    /// A retry of `table` failed. `true` when that was its last attempt, and
    /// the table has been forgotten.
    pub(crate) fn retry_failed(&mut self, table: &FailedDrop) -> bool {
        let Some(known) = self.tables.iter_mut().find(|known| known.is(table)) else {
            return false;
        };
        known.attempts += 1;
        if known.attempts < MAX_ATTEMPTS {
            return false;
        }
        self.forget(table);
        true
    }
}

fn failed_drops() -> &'static Mutex<FailedDrops> {
    static FAILED_DROPS: OnceLock<Mutex<FailedDrops>> = OnceLock::new();
    FAILED_DROPS.get_or_init(Default::default)
}

fn lock() -> std::sync::MutexGuard<'static, FailedDrops> {
    failed_drops().lock().unwrap_or_else(|p| p.into_inner())
}

/// Remember a table for a later cycle of `workspace_id` to drop.
pub(crate) fn remember(workspace_id: Uuid, database: &str, schema: &str, table: &str) {
    let evicted = lock().remember(FailedDrop {
        workspace_id,
        database: database.to_string(),
        schema: schema.to_string(),
        table: table.to_string(),
        attempts: 0,
    });
    tracing::info!(
        %workspace_id,
        database,
        schema,
        table,
        "preagg: the rollup's warehouse table is still there; this workspace's next cycle drops it"
    );
    if let Some(evicted) = evicted {
        tracing::warn!(
            workspace_id = %evicted.workspace_id,
            database = evicted.database,
            schema = evicted.schema,
            table = evicted.table,
            limit = MAX_REMEMBERED,
            "preagg: too many rollup tables are waiting to be dropped; the oldest is left behind"
        );
    }
}

/// The tables remembered for `workspace_id`, oldest first.
#[cfg(test)]
pub(crate) fn remembered(workspace_id: Uuid) -> Vec<FailedDrop> {
    lock().of_workspace(workspace_id)
}

/// Drop the tables remembered for this cycle's workspace. Never fails the
/// cycle. A targeted cycle (a person's Rebuild of one rollup) skips it, so
/// that click is not kept waiting.
pub(crate) async fn retry_workspace(
    host: &CycleHost,
    config: &PreaggWorkerConfig,
    request: &PreaggCycleRequest,
    cancel: &CancellationToken,
) {
    if request.target.is_some() {
        return;
    }
    let workspace_id = config.workspace_id;
    let tables = lock().of_workspace(workspace_id);
    if tables.is_empty() {
        return;
    }
    let deadline = tokio::time::Instant::now() + RETRY_TIMEOUT;
    let mut retry = Retry {
        host,
        workspace_id,
        connectors: HashMap::new(),
        dropped: 0,
    };
    for table in tables.iter().take(MAX_DROPS_PER_CYCLE) {
        if cancel.is_cancelled() || tokio::time::Instant::now() >= deadline {
            break;
        }
        retry.drop_table(table).await;
    }
    let waiting = lock().of_workspace(workspace_id).len();
    tracing::info!(
        %workspace_id,
        dropped = retry.dropped,
        waiting,
        "preagg: retried the rollup table drops that failed earlier"
    );
}

/// One cycle's retry for one workspace.
struct Retry<'a> {
    host: &'a CycleHost,
    workspace_id: Uuid,
    /// The connector of each database asked for so far. `None` once a
    /// database did not answer in this cycle.
    connectors: HashMap<String, Option<Arc<dyn DatabaseConnector>>>,
    dropped: usize,
}

impl Retry<'_> {
    /// `database`'s connector, asked for once. `None` when the database did
    /// not answer earlier in this cycle.
    async fn connector(&mut self, database: &str) -> Option<Arc<dyn DatabaseConnector>> {
        if let Some(known) = self.connectors.get(database) {
            return known.clone();
        }
        let connector = match self.host.ctx.get_connector(database).await {
            Ok(connector) => Some(connector),
            Err(e) => {
                tracing::warn!(
                    workspace_id = %self.workspace_id,
                    database,
                    error = %e,
                    "preagg: no connector to retry the failed rollup table drops with"
                );
                None
            }
        };
        self.connectors
            .insert(database.to_string(), connector.clone());
        connector
    }

    /// Try one remembered table's drop again.
    async fn drop_table(&mut self, table: &FailedDrop) {
        if !self.host.views.is_database_configured(&table.database) {
            // The workspace no longer has this database: nothing to drop with.
            lock().forget(table);
            return;
        }
        if crate::built_table::is_in_flight(&table.database, &table.schema, &table.table) {
            // A build of the same name is running now. It drops the table.
            return;
        }
        let Some(connector) = self.connector(&table.database).await else {
            return;
        };
        let dialect = crate::rebuild::connector_to_airlayer_dialect(connector.dialect());
        let fq_table = dialect.qualify_table(&table.schema, &table.table);
        if crate::built_table::drop_table(&connector, &fq_table).await {
            lock().forget(table);
            self.dropped += 1;
            return;
        }
        if lock().retry_failed(table) {
            tracing::warn!(
                workspace_id = %self.workspace_id,
                database = table.database,
                table = %fq_table,
                attempts = MAX_ATTEMPTS,
                "preagg: gave up dropping the rollup's warehouse table; it is left behind"
            );
        }
        // The warehouse is probably still away: no more statements for this
        // database in this cycle.
        self.connectors.insert(table.database.clone(), None);
    }
}

#[cfg(test)]
mod tests;
