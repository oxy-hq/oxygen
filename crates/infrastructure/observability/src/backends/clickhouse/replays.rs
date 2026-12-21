//! The session-replay index: one row per stored chunk, in
//! `custom_app_replay_chunks`.
//!
//! The recording itself lives in the asset bucket; these rows say where each
//! chunk is and what it held (clicks, errors, screens), counted once at
//! ingest. A session list is then one aggregate over rows, never a read of
//! recordings.
//!
//! A client that retries a chunk writes a second row for the same
//! `(recording_id, seq)`. Every read collapses those with `LIMIT 1 BY`, so a
//! retry neither doubles a count nor lists a chunk twice.

pub(super) mod facets;
pub(super) mod forms;
pub(super) mod insert;
pub(super) mod list;

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::Deserialize;

use super::ClickHouseObservabilityStorage;
use super::custom_apps::{BindParams, bound_equals, escape_sql_literal};
use crate::session_insights::AppKey;
use crate::types::ReplayChunkRef;

/// The table. Retention (30 days) is applied at boot by `RETENTION_TABLES`.
pub const TABLE: &str = "custom_app_replay_chunks";

/// How long before a window a recording seen in it is still read: the session
/// list sums a row over its chunks from here, and the facets count the same
/// recordings the same way, so a page opened just before the window is not
/// counted short. Most pages are open for minutes; one open for longer is
/// counted from a day before the window.
pub(super) const EARLIER_HOURS: u32 = 24;

/// Ends a privacy delete's lightweight `DELETE FROM`: it answers once the rows
/// are masked on every replica, so the console's read right after it no longer
/// finds them (an `ALTER TABLE … DELETE` left to run in the background still
/// returned every row). Masking writes one column; a synchronous
/// `ALTER TABLE … DELETE` would rewrite every part holding a matching row while
/// the admin's request waits. [`purge_masked`] removes the bytes later.
pub(super) const WAIT_FOR_DELETE: &str = " SETTINGS lightweight_deletes_sync = 2";

/// A lightweight delete hides rows at once but leaves their bytes on disk until
/// the part next merges, which for an old day may be its 30-day drop. This
/// queues a rewrite of the masked parts and answers at once. It runs from the
/// claimed six-hourly insights sweep, not per delete: one rewrite covers every
/// delete since the last, where one per delete would rewrite most of a shared,
/// day-partitioned table each time.
pub(super) async fn purge_masked(
    storage: &ClickHouseObservabilityStorage,
    table: &str,
) -> Result<(), OxyError> {
    storage
        .client()
        .query(&purge_sql(table))
        .execute()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse {table} purge failed: {e}")))
}

fn purge_sql(table: &str) -> String {
    format!("ALTER TABLE {table} APPLY DELETED MASK SETTINGS mutations_sync = 0")
}

#[derive(Debug, Deserialize, Row)]
struct ChunkRefRow {
    seq: u32,
    object_key: String,
    landed_ms: i64,
}

#[derive(Debug, Deserialize, Row)]
struct KeyRow {
    object_key: String,
}

pub(super) fn chunks_sql(org_id: &str, app_id: &str, landed_after_ms: Option<i64>) -> String {
    let landed = landed_after_ms
        .map(|ms| format!(" AND timestamp >= fromUnixTimestamp64Milli(toInt64({ms}))"))
        .unwrap_or_default();
    format!(
        "SELECT seq, object_key, toUnixTimestamp64Milli(timestamp) AS landed_ms FROM {TABLE} \
         WHERE org_id = '{org}' AND app_id = '{app}'{recording}{landed} \
         ORDER BY seq ASC, timestamp DESC \
         LIMIT 1 BY seq",
        org = escape_sql_literal(org_id),
        app = escape_sql_literal(app_id),
        recording = bound_equals("recording_id"),
    )
}

pub(super) async fn chunks(
    storage: &ClickHouseObservabilityStorage,
    org_id: &str,
    app_id: &str,
    recording_id: &str,
    landed_after_ms: Option<i64>,
) -> Result<Vec<ReplayChunkRef>, OxyError> {
    let rows = storage
        .read_client()
        .query(&chunks_sql(org_id, app_id, landed_after_ms))
        .params(&[("recording_id", recording_id)])
        .fetch_all::<ChunkRefRow>()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse replay chunks failed: {e}")))?;
    Ok(rows
        .into_iter()
        .map(|r| ReplayChunkRef {
            seq: r.seq,
            object_key: r.object_key,
            landed_ms: r.landed_ms,
        })
        .collect())
}

/// One viewer's rows in one app; with `received_by_ms`, only the chunks the
/// server took in at or before then (`timestamp` is the ingest's clock).
fn user_scope(app: AppKey<'_>, received_by_ms: Option<i64>) -> String {
    let received = received_by_ms
        .map(|ms| format!(" AND timestamp <= fromUnixTimestamp64Milli(toInt64({ms}))"))
        .unwrap_or_default();
    format!(
        "org_id = '{org}' AND app_id = '{app}'{user}{received}",
        org = escape_sql_literal(app.org_id),
        app = escape_sql_literal(app.app_id),
        user = bound_equals("user_id"),
    )
}

pub(super) async fn keys_for_user(
    storage: &ClickHouseObservabilityStorage,
    app: AppKey<'_>,
    user_id: &str,
    received_by_ms: Option<i64>,
) -> Result<Vec<String>, OxyError> {
    let sql = format!(
        "SELECT DISTINCT object_key FROM {TABLE} WHERE {}",
        user_scope(app, received_by_ms)
    );
    let rows = storage
        .read_client()
        .query(&sql)
        .params(&[("user_id", user_id)])
        .fetch_all::<KeyRow>()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse replay keys failed: {e}")))?;
    Ok(rows.into_iter().map(|r| r.object_key).collect())
}

/// A write, so it runs on the write client. It answers once the rows are
/// masked ([`WAIT_FOR_DELETE`]); their bytes go with the next purge
/// ([`purge_masked`]).
pub(super) async fn delete_for_user(
    storage: &ClickHouseObservabilityStorage,
    app: AppKey<'_>,
    user_id: &str,
    received_by_ms: Option<i64>,
) -> Result<(), OxyError> {
    storage
        .client()
        .query(&delete_for_user_sql(app, received_by_ms))
        .params(&[("user_id", user_id)])
        .execute()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse replay delete failed: {e}")))
}

fn delete_for_user_sql(app: AppKey<'_>, received_by_ms: Option<i64>) -> String {
    format!(
        "DELETE FROM {TABLE} WHERE {}{WAIT_FOR_DELETE}",
        user_scope(app, received_by_ms)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: AppKey<'static> = AppKey {
        org_id: "o",
        app_id: "a",
    };

    /// Lightweight and waited for: the rows are hidden when it answers, without a
    /// part rewrite in the request; the purge queues the rewrite without a wait.
    #[test]
    fn a_persons_delete_answers_once_their_rows_are_gone() {
        let sql = delete_for_user_sql(APP, None);
        assert!(
            sql.starts_with(&format!("DELETE FROM {TABLE} WHERE ")),
            "{sql}"
        );
        assert!(
            sql.ends_with(" SETTINGS lightweight_deletes_sync = 2"),
            "{sql}"
        );
        assert_eq!(
            purge_sql(TABLE),
            format!("ALTER TABLE {TABLE} APPLY DELETED MASK SETTINGS mutations_sync = 0"),
            "the purge never waits for the rewrite"
        );
        assert!(
            !sql.contains("timestamp"),
            "the first pass takes every row: {sql}"
        );
    }

    /// The follow-up pass takes only what the server had taken in by the first
    /// one, so a person still using the app keeps what they record after it.
    #[test]
    fn a_follow_up_pass_takes_only_what_had_arrived_by_the_delete() {
        let bound = " AND timestamp <= fromUnixTimestamp64Milli(toInt64(1700000000123))";
        let delete = delete_for_user_sql(APP, Some(1_700_000_000_123));
        assert!(delete.contains(bound), "{delete}");
        assert!(
            delete.ends_with(" SETTINGS lightweight_deletes_sync = 2"),
            "{delete}"
        );
        assert!(user_scope(APP, Some(1_700_000_000_123)).ends_with(bound));
    }

    #[test]
    fn a_retried_chunk_is_counted_once() {
        assert!(chunks_sql("o", "a", None).contains("LIMIT 1 BY seq"));
    }

    /// A live read names when its recording could have begun, so the store
    /// reads only that stretch of the app's index; a whole read names none.
    #[test]
    fn a_live_chunk_read_is_bounded_in_time() {
        let bounded = chunks_sql("o", "a", Some(1_764_550_000_000));
        assert!(
            bounded.contains("timestamp >= fromUnixTimestamp64Milli(toInt64(1764550000000))"),
            "{bounded}"
        );
        assert!(!chunks_sql("o", "a", None).contains("fromUnixTimestamp64Milli"));
        assert!(bounded.contains("toUnixTimestamp64Milli(timestamp) AS landed_ms"));
    }
}
