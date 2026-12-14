//! Collecting compiled revisions: their blobs first, then their rows.
//!
//! A compile uploads each semantic view and topic body to the compile-boundary
//! bucket ([`crate::blob_store`]) and names the key on its row
//! (`semantic_views.compiled_sql_blob_key`, `semantic_topics.…`). Retention
//! used to delete the rows of an old revision and leave the objects, so the
//! bucket kept every body any revision ever had.
//!
//! # What a revision owns
//!
//! Nothing outright. A key is content-addressed inside its workspace
//! (`workspaces/<workspace>/<kind>/<name>-<sha>.yml`,
//! [`crate::blob_store::canonical_key`]), so every revision in which a view
//! did not change names the same object. The rule is therefore on the key:
//!
//! > a blob is deleted once **every** revision that names it is collectable.
//!
//! Collectable is the retention rule, stated once ([`collectable_sql`]):
//! finished longer ago than the window, and not in use
//! ([`REVISION_IN_USE`]: no workspace serves it, no app build and no app
//! environment pins it). The current revision of a workspace is never
//! collectable, so a view that has not changed since keeps its blob for as
//! long as it is served.
//!
//! Only keys with the compiler's own layout, under the workspace of the
//! revision that names them, are ever deleted
//! ([`crate::blob_store::is_compiled_blob_key`]). The DuckDB mirror
//! (`workspaces/<id>/duckdb/…`), the runtime artifacts (`runtime/results`,
//! `runtime/charts`, `runtime/react-results`) and the pre-aggregation rollups
//! (`runtime/preagg`) share the bucket and are keyed by workspace, not by
//! revision: none of them is touched here.
//!
//! # Blobs first, rows second
//!
//! The rows are the only record of which keys a revision named, so they are
//! what remembers the work: a pass that dies after deleting the objects and
//! before deleting the rows leaves rows that name objects already gone, and
//! the next pass finds the same revisions, deletes the same keys again (S3
//! answers an absent key as deleted) and removes the rows. The other order
//! would need a table of owed deletes to survive the same crash.
//!
//! What that order costs is a row that names a missing object: for a moment
//! on every pass, and for longer when a revision is promoted or pinned between
//! the two steps (the row delete re-checks the rule and keeps it), or when a
//! compile re-uploads the very body an old revision had while its key is being
//! collected. All three read correctly, because the object is a copy: a reader
//! that misses it serialises the row's own `definition`
//! (`oxy_config_loader::config::scan::resolve_body`), and a revision compiled
//! since the manifest reads `compiled_sources` and never asks S3.
//!
//! # A store that refuses
//!
//! When the bucket refuses a delete, the rows of that chunk are **held**: kept
//! so the next pass can try again. Not for ever. A refusal that never clears (a
//! role without `s3:DeleteObject`) would otherwise stop row retention for
//! good, and the `*_definitions` tables are the ones that must stay bounded.
//! A revision more than [`BLOB_FAILURE_HOLD`] past the window is deleted
//! whatever the store said, and its blobs are reported as left behind.
//! Candidates come oldest first, so those are always reached.
//!
//! # Bounds
//!
//! A pass takes [`REVISION_CHUNK`] revisions at a time, at most [`MAX_CHUNKS`]
//! chunks, and starts no chunk after [`PASS_BUDGET`]; what is left is the next
//! pass's. Every statement is its own transaction and every S3 request has the
//! store's own timeout. Replicas run it uncoordinated: two that take the same
//! chunk delete the same keys twice and the same rows once.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use uuid::Uuid;

use crate::blob_store::{self, BlobError};
use crate::served_revision::REVISION_IN_USE;

/// Revisions taken per chunk: their keys are read, their blobs deleted and
/// their rows deleted before the next chunk starts.
pub const REVISION_CHUNK: u64 = 100;
/// Chunks per pass, so one pass deletes at most a thousand revisions.
pub const MAX_CHUNKS: usize = 10;
/// How long a pass may keep starting chunks.
pub const PASS_BUDGET: Duration = Duration::from_secs(60);
/// How far past the window a revision's rows wait for a store that refuses to
/// delete its blobs.
pub const BLOB_FAILURE_HOLD: Duration = Duration::from_secs(7 * 86_400);

/// The retention rule: a SQL predicate over `revisions r` that holds for a
/// revision retention may delete. `$1` is the window in seconds.
pub fn collectable_sql() -> String {
    format!(
        "(r.finished_at IS NOT NULL \
          AND r.finished_at < now() - ($1::bigint * interval '1 second') \
          AND NOT {REVISION_IN_USE})"
    )
}

/// A revision retention may delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub revision_id: Uuid,
    /// More than [`BLOB_FAILURE_HOLD`] past the window: its rows go even when
    /// the store refuses its blobs.
    pub overdue: bool,
}

/// A blob key and the workspace of the revision whose row names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NamedKey {
    pub workspace_id: Uuid,
    pub key: String,
}

/// The revisions and what their rows name. Postgres in production
/// ([`PgLedger`]); a map in the tests.
#[async_trait]
pub trait RevisionLedger: Send + Sync {
    /// Up to `limit` collectable revisions, the longest finished first.
    async fn collectable(&self, limit: u64) -> Result<Vec<Candidate>, DbErr>;
    /// Every blob key a row of `revisions` names.
    async fn keys_named_by(&self, revisions: &[Uuid]) -> Result<Vec<NamedKey>, DbErr>;
    /// The keys of `keys` that a revision which is **not** collectable names,
    /// among the workspaces `revisions` belong to.
    async fn keys_kept(
        &self,
        revisions: &[Uuid],
        keys: &[String],
    ) -> Result<HashSet<String>, DbErr>;
    /// Delete the revisions of `revisions` that are still collectable, with
    /// their `*_definitions` rows. How many went.
    async fn delete(&self, revisions: &[Uuid]) -> Result<u64, DbErr>;
}

/// The bucket's delete verb.
#[async_trait]
pub trait BlobDeleter: Send + Sync {
    /// Whether there is a bucket at all. Without one nothing was uploaded, so
    /// a pass skips the key reads.
    fn configured(&self) -> bool;
    /// Delete every key. An absent key is deleted; an `Err` means some may
    /// remain.
    async fn delete(&self, keys: &[String]) -> Result<(), BlobError>;
}

/// The compile-boundary bucket, through [`crate::blob_store`].
pub struct CompileBucket;

#[async_trait]
impl BlobDeleter for CompileBucket {
    fn configured(&self) -> bool {
        blob_store::bucket().is_some()
    }

    async fn delete(&self, keys: &[String]) -> Result<(), BlobError> {
        blob_store::delete_objects(keys).await.map(|_| ())
    }
}

/// How much one pass may do.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub chunk: u64,
    pub chunks: usize,
    pub budget: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            chunk: REVISION_CHUNK,
            chunks: MAX_CHUNKS,
            budget: PASS_BUDGET,
        }
    }
}

/// What one pass did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Collected {
    /// Revisions deleted.
    pub revisions: u64,
    /// Blob keys deleted from the bucket.
    pub blobs: u64,
    /// Revisions kept for the next pass because the store refused their blobs.
    pub held: u64,
    /// Revisions deleted although the store refused their blobs: past the
    /// hold, their objects are left in the bucket.
    pub blobs_left_behind: u64,
    /// The pass stopped on a limit with more to collect.
    pub more: bool,
}

/// One pass: collect chunks until none is left, a limit is reached or the
/// store refuses.
pub async fn collect(
    ledger: &dyn RevisionLedger,
    blobs: &dyn BlobDeleter,
    limits: Limits,
) -> Result<Collected, DbErr> {
    let started = Instant::now();
    let mut out = Collected::default();
    for _ in 0..limits.chunks {
        let chunk = ledger.collectable(limits.chunk).await?;
        let full = chunk.len() as u64 >= limits.chunk;
        // A refusal ends the pass: the store is the same for the next chunk,
        // and the held revisions would be picked again.
        if chunk.is_empty() || !collect_chunk(ledger, blobs, &chunk, &mut out).await? || !full {
            return Ok(out);
        }
        if started.elapsed() >= limits.budget {
            break;
        }
    }
    out.more = true;
    Ok(out)
}

/// Blobs, then rows, for one chunk. `false` when the store refused.
async fn collect_chunk(
    ledger: &dyn RevisionLedger,
    blobs: &dyn BlobDeleter,
    chunk: &[Candidate],
    out: &mut Collected,
) -> Result<bool, DbErr> {
    let all: Vec<Uuid> = chunk.iter().map(|c| c.revision_id).collect();
    let keys = match blobs.configured() {
        true => deletable_keys(ledger, &all).await?,
        false => Vec::new(),
    };
    let refused = match keys.is_empty() {
        true => None,
        false => blobs.delete(&keys).await.err(),
    };
    let Some(error) = refused else {
        out.blobs += keys.len() as u64;
        out.revisions += ledger.delete(&all).await?;
        return Ok(true);
    };
    let overdue: Vec<Uuid> = chunk
        .iter()
        .filter(|c| c.overdue)
        .map(|c| c.revision_id)
        .collect();
    let left_behind = ledger.delete(&overdue).await?;
    out.revisions += left_behind;
    out.blobs_left_behind += left_behind;
    out.held += (all.len() - overdue.len()) as u64;
    tracing::warn!(
        %error,
        keys = keys.len(),
        held = all.len() - overdue.len(),
        left_behind,
        "compile retention: the blob store refused a delete; the revisions are kept for the \
         next pass, except those past the hold, whose blobs stay in the bucket"
    );
    Ok(false)
}

/// The keys of `revisions` that may be deleted: named by them, canonical, and
/// named by no revision that stays.
async fn deletable_keys(
    ledger: &dyn RevisionLedger,
    revisions: &[Uuid],
) -> Result<Vec<String>, DbErr> {
    let named = canonical_keys(ledger.keys_named_by(revisions).await?);
    if named.is_empty() {
        return Ok(named);
    }
    let kept = ledger.keys_kept(revisions, &named).await?;
    Ok(unreferenced(named, &kept))
}

/// The keys with the compiler's layout under their own workspace, once each,
/// in order. Anything else a row holds is not this collector's to delete.
pub fn canonical_keys(named: Vec<NamedKey>) -> Vec<String> {
    let mut keys: Vec<String> = named
        .into_iter()
        .filter(|n| {
            let canonical = blob_store::is_compiled_blob_key(n.workspace_id, &n.key);
            if !canonical {
                tracing::warn!(
                    workspace_id = %n.workspace_id,
                    key = n.key.as_str(),
                    "compile retention: a row names a blob key that is not a compiled blob of \
                     its workspace; it is left in the bucket"
                );
            }
            canonical
        })
        .map(|n| n.key)
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// `named` without the keys a revision that stays still names.
pub fn unreferenced(named: Vec<String>, kept: &HashSet<String>) -> Vec<String> {
    named.into_iter().filter(|k| !kept.contains(k)).collect()
}

/// The ledger over Postgres: `revisions`, `semantic_views`, `semantic_topics`.
pub struct PgLedger<'a> {
    db: &'a DatabaseConnection,
    window_secs: i64,
}

impl<'a> PgLedger<'a> {
    /// A ledger whose window is `retention_days`. Zero days is every finished
    /// revision that is not in use: the caller's "retention is off" check
    /// comes before this.
    pub fn new(db: &'a DatabaseConnection, retention_days: u64) -> Self {
        let window_secs = i64::try_from(retention_days.saturating_mul(86_400)).unwrap_or(i64::MAX);
        Self { db, window_secs }
    }

    fn overdue_secs(&self) -> i64 {
        let hold = i64::try_from(BLOB_FAILURE_HOLD.as_secs()).unwrap_or(i64::MAX);
        self.window_secs.saturating_add(hold)
    }

    fn statement(sql: String, values: Vec<sea_orm::Value>) -> Statement {
        Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)
    }
}

/// `$1` the window, `$2` the limit, `$3` the window plus the hold. Oldest
/// first, so the overdue are never starved by a held chunk and two replicas
/// take the same chunk.
fn collectable_query() -> String {
    format!(
        "SELECT r.revision_id, \
                r.finished_at < now() - ($3::bigint * interval '1 second') AS overdue \
         FROM revisions r \
         WHERE {collectable} \
         ORDER BY r.finished_at, r.revision_id \
         LIMIT $2",
        collectable = collectable_sql()
    )
}

/// `$1` the revisions.
const KEYS_NAMED_BY_SQL: &str = "\
SELECT DISTINCT r.workspace_id, k.key \
FROM revisions r \
JOIN LATERAL ( \
    SELECT v.compiled_sql_blob_key AS key FROM semantic_views v \
    WHERE v.revision_id = r.revision_id AND v.compiled_sql_blob_key IS NOT NULL \
    UNION ALL \
    SELECT t.compiled_sql_blob_key AS key FROM semantic_topics t \
    WHERE t.revision_id = r.revision_id AND t.compiled_sql_blob_key IS NOT NULL \
) k ON TRUE \
WHERE r.revision_id = ANY($1)";

/// `$1` the window, `$2` the revisions being collected, `$3` their keys. A key
/// lives under its workspace's prefix, so only the same workspaces' revisions
/// can name it; of those, the ones that are not collectable keep it.
fn keys_kept_query() -> String {
    format!(
        "SELECT DISTINCT k.key \
         FROM revisions r \
         JOIN LATERAL ( \
             SELECT v.compiled_sql_blob_key AS key FROM semantic_views v \
             WHERE v.revision_id = r.revision_id AND v.compiled_sql_blob_key = ANY($3) \
             UNION ALL \
             SELECT t.compiled_sql_blob_key AS key FROM semantic_topics t \
             WHERE t.revision_id = r.revision_id AND t.compiled_sql_blob_key = ANY($3) \
         ) k ON TRUE \
         WHERE r.workspace_id IN ( \
                 SELECT d.workspace_id FROM revisions d WHERE d.revision_id = ANY($2)) \
           AND NOT {collectable}",
        collectable = collectable_sql()
    )
}

/// `$1` the window, `$2` the revisions. The rule is checked again here, on the
/// row as it is now: a revision promoted or pinned since it was picked stays.
fn delete_query() -> String {
    format!(
        "DELETE FROM revisions r WHERE r.revision_id = ANY($2) AND {collectable}",
        collectable = collectable_sql()
    )
}

#[async_trait]
impl RevisionLedger for PgLedger<'_> {
    async fn collectable(&self, limit: u64) -> Result<Vec<Candidate>, DbErr> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = self
            .db
            .query_all_raw(Self::statement(
                collectable_query(),
                vec![
                    self.window_secs.into(),
                    limit.into(),
                    self.overdue_secs().into(),
                ],
            ))
            .await?;
        rows.iter()
            .map(|row| {
                Ok(Candidate {
                    revision_id: row.try_get("", "revision_id")?,
                    overdue: row.try_get("", "overdue")?,
                })
            })
            .collect()
    }

    async fn keys_named_by(&self, revisions: &[Uuid]) -> Result<Vec<NamedKey>, DbErr> {
        let rows = self
            .db
            .query_all_raw(Self::statement(
                KEYS_NAMED_BY_SQL.to_string(),
                vec![revisions.to_vec().into()],
            ))
            .await?;
        rows.iter()
            .map(|row| {
                Ok(NamedKey {
                    workspace_id: row.try_get("", "workspace_id")?,
                    key: row.try_get("", "key")?,
                })
            })
            .collect()
    }

    async fn keys_kept(
        &self,
        revisions: &[Uuid],
        keys: &[String],
    ) -> Result<HashSet<String>, DbErr> {
        let rows = self
            .db
            .query_all_raw(Self::statement(
                keys_kept_query(),
                vec![
                    self.window_secs.into(),
                    revisions.to_vec().into(),
                    keys.to_vec().into(),
                ],
            ))
            .await?;
        rows.iter().map(|row| row.try_get("", "key")).collect()
    }

    async fn delete(&self, revisions: &[Uuid]) -> Result<u64, DbErr> {
        if revisions.is_empty() {
            return Ok(0);
        }
        let done = self
            .db
            .execute_raw(Self::statement(
                delete_query(),
                vec![self.window_secs.into(), revisions.to_vec().into()],
            ))
            .await?;
        Ok(done.rows_affected())
    }
}

/// One retention pass over Postgres and the compile-boundary bucket.
pub async fn collect_revisions(
    db: &DatabaseConnection,
    retention_days: u64,
) -> Result<Collected, DbErr> {
    collect(
        &PgLedger::new(db, retention_days),
        &CompileBucket,
        Limits::default(),
    )
    .await
}

#[cfg(test)]
#[path = "blob_gc_tests.rs"]
mod tests;
