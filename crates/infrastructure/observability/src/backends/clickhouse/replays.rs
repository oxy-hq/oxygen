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

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::{Deserialize, Serialize};

use super::ClickHouseObservabilityStorage;
use super::custom_apps::{BindParams, bound_equals, escape_sql_literal};
use crate::session_insights::AppKey;
use crate::types::{
    CustomAppReplayChunkRecord, DeviceBand, ReplayChunkRef, ReplayClick, ReplayField, ReplayQuery,
    ReplaySubmit, ReplaySummary,
};

/// The table. Retention (30 days) is applied at boot by `RETENTION_TABLES`.
pub const TABLE: &str = "custom_app_replay_chunks";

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

#[derive(Debug, Serialize, Row)]
struct ChunkInsertRow {
    timestamp: i64,
    org_id: String,
    app_id: String,
    environment: String,
    build_id: String,
    recording_id: String,
    session_id: String,
    user_id: String,
    user_email: String,
    seq: u32,
    object_key: String,
    bytes: u32,
    events: u32,
    first_event_ms: i64,
    last_event_ms: i64,
    clicks: u32,
    rage_clicks: u32,
    errors: u32,
    network_errors: u32,
    navigations: u32,
    dead_clicks: u32,
    paths: Vec<String>,
    user_agent: String,
    viewport_width: u32,
    click_paths: Vec<String>,
    click_x: Vec<i32>,
    click_y: Vec<i32>,
    click_vw: Vec<u32>,
    click_dw: Vec<u32>,
    click_dh: Vec<u32>,
    click_el: Vec<String>,
    click_ms: Vec<i64>,
    click_sc: Vec<String>,
    scroll_paths: Vec<String>,
    scroll_depth: Vec<u8>,
    scroll_vw: Vec<u32>,
    ip: String,
    tags: Vec<String>,
    field_paths: Vec<String>,
    field_forms: Vec<String>,
    field_names: Vec<String>,
    field_ms: Vec<u32>,
    field_filled: Vec<u8>,
    field_at: Vec<i64>,
    submit_paths: Vec<String>,
    submit_forms: Vec<String>,
}

/// A chunk's clicks as the table's parallel `click_*` columns.
#[derive(Default)]
struct ClickColumns {
    paths: Vec<String>,
    x: Vec<i32>,
    y: Vec<i32>,
    vw: Vec<u32>,
    dw: Vec<u32>,
    dh: Vec<u32>,
    el: Vec<String>,
    ms: Vec<i64>,
    sc: Vec<String>,
}

fn click_columns(clicks: Vec<ReplayClick>) -> ClickColumns {
    let mut out = ClickColumns::default();
    for k in clicks {
        out.paths.push(k.path);
        out.x.push(k.x);
        out.y.push(k.y);
        out.vw.push(k.viewport_width);
        out.dw.push(k.doc_width);
        out.dh.push(k.doc_height);
        out.el.push(k.element);
        out.ms.push(k.ms);
        out.sc.push(k.scroller);
    }
    out
}

/// A chunk's field visits and submits as the `field_*` and `submit_*` columns.
#[derive(Default)]
struct FormColumns {
    paths: Vec<String>,
    forms: Vec<String>,
    names: Vec<String>,
    ms: Vec<u32>,
    filled: Vec<u8>,
    at: Vec<i64>,
    submit_paths: Vec<String>,
    submit_forms: Vec<String>,
}

fn form_columns(fields: Vec<ReplayField>, submits: Vec<ReplaySubmit>) -> FormColumns {
    let mut out = FormColumns::default();
    for f in fields {
        out.paths.push(f.path);
        out.forms.push(f.form);
        out.names.push(f.field);
        out.ms.push(f.ms);
        out.filled.push(u8::from(f.filled));
        out.at.push(f.at);
    }
    for s in submits {
        out.submit_paths.push(s.path);
        out.submit_forms.push(s.form);
    }
    out
}

impl From<CustomAppReplayChunkRecord> for ChunkInsertRow {
    fn from(c: CustomAppReplayChunkRecord) -> Self {
        let clicks = click_columns(c.clicks_at);
        let forms = form_columns(c.fields, c.submits);
        Self {
            timestamp: c.timestamp_ms,
            org_id: c.org_id,
            app_id: c.app_id,
            environment: c.environment,
            build_id: c.build_id,
            recording_id: c.recording_id,
            session_id: c.session_id,
            user_id: c.user_id,
            user_email: c.user_email,
            seq: c.seq,
            object_key: c.object_key,
            bytes: c.bytes,
            events: c.events,
            first_event_ms: c.first_event_ms,
            last_event_ms: c.last_event_ms,
            clicks: c.clicks,
            rage_clicks: c.rage_clicks,
            errors: c.errors,
            network_errors: c.network_errors,
            navigations: c.navigations,
            dead_clicks: c.dead_clicks,
            paths: c.paths,
            user_agent: c.user_agent,
            viewport_width: c.viewport_width,
            click_paths: clicks.paths,
            click_x: clicks.x,
            click_y: clicks.y,
            click_vw: clicks.vw,
            click_dw: clicks.dw,
            click_dh: clicks.dh,
            click_el: clicks.el,
            click_ms: clicks.ms,
            click_sc: clicks.sc,
            scroll_paths: c.scrolls.iter().map(|k| k.path.clone()).collect(),
            scroll_depth: c.scrolls.iter().map(|k| k.depth).collect(),
            scroll_vw: c.scrolls.iter().map(|k| k.viewport_width).collect(),
            field_paths: forms.paths,
            field_forms: forms.forms,
            field_names: forms.names,
            field_ms: forms.ms,
            field_filled: forms.filled,
            field_at: forms.at,
            submit_paths: forms.submit_paths,
            submit_forms: forms.submit_forms,
            ip: c.ip,
            tags: c.tags,
        }
    }
}

#[derive(Debug, Deserialize, Row)]
struct SummaryRow {
    recording_id: String,
    session_id: String,
    user_id: String,
    user_email: String,
    environment: String,
    build_id: String,
    started_at: String,
    ended_at: String,
    duration_ms: u64,
    chunks: u64,
    bytes: u64,
    events: u64,
    clicks: u64,
    rage_clicks: u64,
    errors: u64,
    network_errors: u64,
    navigations: u64,
    dead_clicks: u64,
    paths: Vec<String>,
    user_agent: String,
    viewport_width: u32,
    ip: String,
    tags: Vec<String>,
}

impl From<SummaryRow> for ReplaySummary {
    fn from(r: SummaryRow) -> Self {
        Self {
            recording_id: r.recording_id,
            session_id: r.session_id,
            user_id: r.user_id,
            user_email: r.user_email,
            environment: r.environment,
            build_id: r.build_id,
            started_at: r.started_at,
            ended_at: r.ended_at,
            duration_ms: r.duration_ms,
            chunks: r.chunks,
            bytes: r.bytes,
            events: r.events,
            clicks: r.clicks,
            rage_clicks: r.rage_clicks,
            errors: r.errors,
            network_errors: r.network_errors,
            navigations: r.navigations,
            dead_clicks: r.dead_clicks,
            paths: r.paths,
            user_agent: r.user_agent,
            viewport_width: r.viewport_width,
            ip: r.ip,
            tags: r.tags,
        }
    }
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

pub(super) async fn insert(
    storage: &ClickHouseObservabilityStorage,
    chunks: Vec<CustomAppReplayChunkRecord>,
) -> Result<(), OxyError> {
    if chunks.is_empty() {
        return Ok(());
    }
    let mut insert = storage
        .client()
        .insert::<ChunkInsertRow>(TABLE)
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse insert init failed: {e}")))?;
    for chunk in chunks {
        insert
            .write(&ChunkInsertRow::from(chunk))
            .await
            .map_err(|e| OxyError::RuntimeError(format!("ClickHouse {TABLE} write failed: {e}")))?;
    }
    insert
        .end()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse {TABLE} insert failed: {e}")))
}

/// The environment filter. Empty is production, matching every other
/// custom-app read.
fn environment_clause(environment: &str) -> String {
    let env = if environment.is_empty() {
        "production"
    } else {
        environment
    };
    format!(" AND environment = '{}'", escape_sql_literal(env))
}

/// The filters a caller narrowed by, as placeholders. Their values are bound by
/// [`query_params`], never written into the SQL.
fn caller_filters(query: &ReplayQuery) -> String {
    let mut out = String::new();
    for (column, value) in [
        ("user_id", &query.user_id),
        ("recording_id", &query.recording_id),
        ("build_id", &query.build_id),
    ] {
        if !value.is_empty() {
            out.push_str(&bound_equals(column));
        }
    }
    out.push_str(&recording_filters(query));
    out
}

/// The filters a recording matches when any one of its chunks does: a screen it
/// reached, a tag the app set, the band its viewport was in. Each is a set of
/// recordings over the same window, so it narrows before the list is capped.
fn recording_filters(query: &ReplayQuery) -> String {
    let mut conditions = Vec::new();
    if !query.path.is_empty() {
        conditions.push("has(paths, {path:String})".to_string());
    }
    if !query.tag.is_empty() {
        conditions.push("has(tags, {tag:String})".to_string());
    }
    if query.band != DeviceBand::Any {
        let band = super::replay_heatmap::band_clause(query.band, "viewport_width");
        conditions.push(format!("viewport_width > 0{band}"));
    }
    conditions
        .into_iter()
        .map(|condition| {
            format!(
                " AND recording_id IN (SELECT recording_id FROM {TABLE} \
                 WHERE org_id = '{org}' AND app_id = '{app}' \
                 AND timestamp >= now() - INTERVAL {hours} HOUR AND {condition})",
                org = escape_sql_literal(&query.org_id),
                app = escape_sql_literal(&query.app_id),
                hours = query.hours.max(1),
            )
        })
        .collect()
}

fn query_params(query: &ReplayQuery) -> Vec<(&'static str, &str)> {
    [
        ("user_id", query.user_id.as_str()),
        ("recording_id", query.recording_id.as_str()),
        ("build_id", query.build_id.as_str()),
        ("path", query.path.as_str()),
        ("tag", query.tag.as_str()),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .collect()
}

/// Recordings, newest first. The inner query keeps one row per chunk (a
/// retried chunk wrote two); the outer one sums them per recording.
pub(super) fn list_sql(query: &ReplayQuery) -> String {
    format!(
        "SELECT recording_id, \
         any(session_id) AS session_id, \
         any(user_id) AS user_id, \
         any(user_email) AS user_email, \
         any(environment) AS environment, \
         argMax(build_id, seq) AS build_id, \
         {started} AS started_at, \
         {ended} AS ended_at, \
         toUInt64(greatest(max(last_event_ms) - min(first_event_ms), 0)) AS duration_ms, \
         count() AS chunks, \
         sum(bytes) AS bytes, \
         sum(events) AS events, \
         sum(clicks) AS clicks, \
         sum(rage_clicks) AS rage_clicks, \
         sum(errors) AS errors, \
         sum(network_errors) AS network_errors, \
         sum(navigations) AS navigations, \
         sum(dead_clicks) AS dead_clicks, \
         arrayDistinct(arrayFlatten(arrayMap(x -> x.2, arraySort(x -> x.1, groupArray((seq, paths)))))) AS paths, \
         any(user_agent) AS user_agent, \
         max(viewport_width) AS viewport_width, \
         anyIf(ip, ip != '') AS ip, \
         arrayDistinct(groupArrayArray(tags)) AS tags \
         FROM (\
           SELECT * FROM {TABLE} \
           WHERE org_id = '{org}' AND app_id = '{app}'{env}{filters} \
           AND timestamp >= now() - INTERVAL {hours} HOUR \
           ORDER BY timestamp DESC \
           LIMIT 1 BY recording_id, seq\
         ) \
         GROUP BY recording_id \
         ORDER BY max(timestamp) DESC \
         LIMIT {limit}",
        started = super::iso_utc("min(timestamp)"),
        ended = super::iso_utc("max(timestamp)"),
        org = escape_sql_literal(&query.org_id),
        app = escape_sql_literal(&query.app_id),
        env = environment_clause(&query.environment),
        filters = caller_filters(query),
        hours = query.hours.max(1),
        limit = query.limit.max(1),
    )
}

pub(super) async fn list(
    storage: &ClickHouseObservabilityStorage,
    query: &ReplayQuery,
) -> Result<Vec<ReplaySummary>, OxyError> {
    let rows = storage
        .read_client()
        .query(&list_sql(query))
        .params(&query_params(query))
        .fetch_all::<SummaryRow>()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse replay list failed: {e}")))?;
    Ok(rows.into_iter().map(ReplaySummary::from).collect())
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

    fn query() -> ReplayQuery {
        ReplayQuery {
            org_id: "o".into(),
            app_id: "a".into(),
            environment: String::new(),
            hours: 24,
            limit: 50,
            ..Default::default()
        }
    }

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
        assert!(list_sql(&query()).contains("LIMIT 1 BY recording_id, seq"));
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

    #[test]
    fn an_empty_environment_reads_production() {
        assert!(list_sql(&query()).contains("environment = 'production'"));
        let mut q = query();
        q.environment = "staging".into();
        assert!(list_sql(&q).contains("environment = 'staging'"));
    }

    #[test]
    fn caller_values_are_bound_not_written() {
        let mut q = query();
        q.user_id = "x' OR 1=1 --".into();
        q.recording_id = "r".into();
        let sql = list_sql(&q);
        assert!(!sql.contains("OR 1=1"), "{sql}");
        assert!(sql.contains("user_id = {user_id:String}"));
        assert!(sql.contains("recording_id = {recording_id:String}"));
        assert_eq!(query_params(&q).len(), 2);
        assert!(query_params(&query()).is_empty());
    }

    /// A screen, a tag and a band narrow by recording, before the list is
    /// capped: a recording counts when any chunk of it matched. A build
    /// narrows by chunk, like a person.
    #[test]
    fn filters_narrow_recordings_and_bind_their_values() {
        let mut q = query();
        q.path = "/checklists".into();
        q.tag = "store=7".into();
        q.build_id = "b'1".into();
        q.band = DeviceBand::Tablet;
        let sql = list_sql(&q);
        assert!(sql.contains("has(paths, {path:String})"), "{sql}");
        assert!(sql.contains("has(tags, {tag:String})"), "{sql}");
        assert!(sql.contains("build_id = {build_id:String}"), "{sql}");
        assert!(
            sql.contains("viewport_width > 0 AND viewport_width >= 600 AND viewport_width < 1200")
        );
        assert_eq!(
            sql.matches("recording_id IN (SELECT recording_id").count(),
            3
        );
        assert!(!sql.contains("b'1") && !sql.contains("store=7"), "{sql}");
        assert_eq!(query_params(&q).len(), 3);
        // The filters read before the cap: they sit in the inner WHERE.
        let inner = sql.find("LIMIT 1 BY recording_id, seq").unwrap();
        assert!(sql.find("has(tags").unwrap() < inner);
    }

    #[test]
    fn a_session_carries_its_address_and_tags() {
        let sql = list_sql(&query());
        assert!(sql.contains("anyIf(ip, ip != '') AS ip"));
        assert!(sql.contains("arrayDistinct(groupArrayArray(tags)) AS tags"));
    }

    #[test]
    fn ids_this_process_loaded_are_escaped() {
        let mut q = query();
        q.org_id = "o'rg".into();
        assert!(list_sql(&q).contains("org_id = 'o''rg'"));
    }
}
