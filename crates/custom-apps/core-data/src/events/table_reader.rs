//! The door the table tracker and the read plane's lake sweep read DuckLake
//! through (app events design §7.2): the snapshot range, the table's columns,
//! which snapshots changed it, what each changed, and which tables changed.
//! The trait and its vocabulary, down from `oxy-api-custom-apps`'
//! `app_events::table_watch::reader` in custom-apps split C5-prep, so the
//! functions group's lake sweep names the door without naming the tracker.
//! Production's implementation, `AirhouseTableReader`, and the process's
//! reader (`reader()` / `install_reader`, the test hook) stay in the surface.

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::table::{ChangePage, Changed};

/// Why a read did not answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// The workspace has no Airhouse (or the deployment has none): nothing to
    /// watch, and no failure either.
    #[error("the workspace has no Airhouse")]
    NotConfigured,
    /// The snapshot (or the range from it) has been expired.
    #[error("snapshot expired: {0}")]
    SnapshotGone(String),
    /// The table or schema is not there.
    #[error("table missing: {0}")]
    TableMissing(String),
    #[error("{0}")]
    Failed(String),
}

/// The oldest and newest snapshot DuckLake still holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotRange {
    pub oldest: i64,
    pub newest: i64,
}

/// A table's columns: name to type, in name order.
pub type Columns = BTreeMap<String, String>;

#[async_trait]
pub trait TableReader: Send + Sync {
    /// The snapshots DuckLake holds. `Err(NotConfigured)` for a workspace
    /// with no Airhouse.
    async fn snapshots(&self, workspace_id: Uuid) -> Result<SnapshotRange, ReadError>;

    /// The newest snapshot taken at or before `at`, if any.
    async fn snapshot_at(
        &self,
        workspace_id: Uuid,
        at: DateTime<Utc>,
    ) -> Result<Option<i64>, ReadError>;

    /// The catalog id of `schema.table` now; `None` when it does not exist. A
    /// `CREATE OR REPLACE` or a drop and create gives the name a new id.
    async fn table_id(
        &self,
        workspace_id: Uuid,
        schema: &str,
        table: &str,
    ) -> Result<Option<i64>, ReadError>;

    /// `schema.table`'s columns; `None` when it does not exist.
    async fn columns(
        &self,
        workspace_id: Uuid,
        schema: &str,
        table: &str,
    ) -> Result<Option<Columns>, ReadError>;

    /// The snapshots in `(after, upto]` that inserted into or deleted from
    /// the table, oldest first. Compaction is not among them.
    async fn changed_snapshots(
        &self,
        workspace_id: Uuid,
        schema: &str,
        table: &str,
        after: i64,
        upto: i64,
    ) -> Result<Vec<i64>, ReadError>;

    /// What `snapshot` changed: the counts, and the rows when at most
    /// [`INLINE_MAX_ROWS`](super::table::INLINE_MAX_ROWS).
    async fn changes_at(
        &self,
        workspace_id: Uuid,
        schema: &str,
        table: &str,
        snapshot: i64,
    ) -> Result<Changed, ReadError>;

    /// One page of what `snapshot` changed, each side from `offset`.
    async fn change_page(
        &self,
        workspace_id: Uuid,
        schema: &str,
        table: &str,
        snapshot: i64,
        limit: usize,
        offset: usize,
    ) -> Result<ChangePage, ReadError>;

    /// The tables, as `(schema, table)`, whose rows, shape or existence the
    /// snapshots in `(after, upto]` changed; compaction changes none.
    async fn changed_tables(
        &self,
        workspace_id: Uuid,
        after: i64,
        upto: i64,
    ) -> Result<Vec<(String, String)>, ReadError>;
}
