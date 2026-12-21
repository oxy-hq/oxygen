//! The session list: recordings over a window, each summed over its chunks.
//!
//! A recording is listed when it has a chunk in the window, and summed over
//! its chunks from a day before the window opened ([`EARLIER_HOURS`]): a page
//! opened just before the window carries its width and first screens in its
//! first chunk, and a row that left them out disagreed with the session it
//! opens. One pass: the inner read takes the longer span, the `HAVING` keeps
//! the recordings the window saw.

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::Deserialize;

use super::super::ClickHouseObservabilityStorage;
use super::super::custom_apps::{BindParams, bound_equals, escape_sql_literal};
use super::{EARLIER_HOURS, TABLE};
use crate::types::{DeviceBand, ReplayQuery, ReplaySummary};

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
    hidden_ms: u64,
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
            hidden_ms: r.hidden_ms,
        }
    }
}

/// The span the chunks are read from: the window and [`EARLIER_HOURS`] before
/// it. A read of one recording by id is not widened: it names the longest
/// window it reads, and is summed over just that.
fn lookback_hours(query: &ReplayQuery) -> u32 {
    let window = query.hours.max(1);
    if query.recording_id.is_empty() {
        window.saturating_add(EARLIER_HOURS)
    } else {
        window
    }
}

/// `query.problems`: a rage click, an error, a failed request or a dead click
/// anywhere in the recording, as the console's `hasProblems` reads a row. A
/// `HAVING` over the row's own sums, so it narrows before the `LIMIT`.
fn problems_clause(query: &ReplayQuery) -> &'static str {
    if query.problems {
        " AND rage_clicks + errors + network_errors + dead_clicks > 0"
    } else {
        ""
    }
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
/// recordings over the span the rows are summed from, so a row's filter and its
/// own screens and width agree, and it narrows before the list is capped.
fn recording_filters(query: &ReplayQuery) -> String {
    let mut conditions = Vec::new();
    if !query.path.is_empty() {
        conditions.push("has(paths, {path:String})".to_string());
    }
    if !query.tag.is_empty() {
        conditions.push("has(tags, {tag:String})".to_string());
    }
    if query.band != DeviceBand::Any {
        let band = super::super::replay_heatmap::band_clause(query.band, "viewport_width");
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
                hours = lookback_hours(query),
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
/// retried chunk wrote two) over [`lookback_hours`]; the outer one sums them
/// per recording and keeps those with a chunk in the window.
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
         arrayDistinct(groupArrayArray(tags)) AS tags, \
         sum(hidden_ms) AS hidden_ms \
         FROM (\
           SELECT * FROM {TABLE} \
           WHERE org_id = '{org}' AND app_id = '{app}'{env}{filters} \
           AND timestamp >= now() - INTERVAL {lookback} HOUR \
           ORDER BY timestamp DESC \
           LIMIT 1 BY recording_id, seq\
         ) \
         GROUP BY recording_id \
         HAVING max(timestamp) >= now() - INTERVAL {hours} HOUR{problems} \
         ORDER BY max(timestamp) DESC \
         LIMIT {limit}",
        started = super::super::iso_utc("min(timestamp)"),
        ended = super::super::iso_utc("max(timestamp)"),
        org = escape_sql_literal(&query.org_id),
        app = escape_sql_literal(&query.app_id),
        env = environment_clause(&query.environment),
        filters = caller_filters(query),
        lookback = lookback_hours(query),
        hours = query.hours.max(1),
        problems = problems_clause(query),
        limit = query.limit.max(1),
    )
}

pub(crate) async fn list(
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

    #[test]
    fn a_retried_chunk_is_counted_once() {
        assert!(list_sql(&query()).contains("LIMIT 1 BY recording_id, seq"));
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
        // Over the span the row is summed from, so a recording whose phone
        // width is in its first chunk, before the window, is still a phone's.
        assert_eq!(sql.matches("INTERVAL 48 HOUR AND ").count(), 3, "{sql}");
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

    /// A row is chosen by the window and summed over its recording from a day
    /// before it, in one pass (#45).
    #[test]
    fn a_row_is_chosen_by_the_window_and_summed_from_a_day_before_it() {
        let sql = list_sql(&query());
        let reads = sql.find("timestamp >= now() - INTERVAL 48 HOUR ORDER BY");
        let one_per_chunk = sql.find("LIMIT 1 BY recording_id, seq");
        assert!(reads.expect(&sql) < one_per_chunk.unwrap(), "{sql}");
        let having = sql.find("HAVING max(timestamp) >= now() - INTERVAL 24 HOUR");
        let having = having.expect(&sql);
        assert!(sql.find("GROUP BY recording_id").unwrap() < having, "{sql}");
        assert!(having < sql.rfind(" LIMIT 50").unwrap(), "{sql}");
    }

    /// The read of one recording by id names the longest window already, and
    /// is summed over exactly that.
    #[test]
    fn one_recordings_read_is_not_widened() {
        let mut q = query();
        q.recording_id = "r".into();
        let sql = list_sql(&q);
        assert!(!sql.contains("INTERVAL 48 HOUR"), "{sql}");
        assert!(sql.contains("timestamp >= now() - INTERVAL 24 HOUR ORDER BY"));
    }

    /// "With problems" is a `HAVING` over the row's sums, before the cap (#32).
    #[test]
    fn problems_narrow_the_list_before_the_cap() {
        let mut q = query();
        q.problems = true;
        let sql = list_sql(&q);
        let problems = sql.find(" AND rage_clicks + errors + network_errors + dead_clicks > 0");
        let problems = problems.expect(&sql);
        assert!(sql.find("HAVING ").unwrap() < problems, "{sql}");
        assert!(problems < sql.rfind(" LIMIT 50").unwrap(), "{sql}");
        assert!(!list_sql(&query()).contains("dead_clicks > 0"));
    }

    /// The hidden time is summed like any other count, so active time is the
    /// duration less it (#11).
    #[test]
    fn a_row_carries_its_hidden_time() {
        assert!(list_sql(&query()).contains("sum(hidden_ms) AS hidden_ms"));
    }
}
