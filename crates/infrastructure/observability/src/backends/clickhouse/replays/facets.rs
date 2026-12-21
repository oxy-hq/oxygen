//! What a session list can be narrowed to: the people, screens, viewport
//! bands, builds and tags recorded over a window, each with how many
//! recordings have it. One read per facet, all at once.
//!
//! Counted with `uniqExact(recording_id)`, so a chunk a client retried (two
//! rows) counts once without the `LIMIT 1 BY` the sums need.
//!
//! The recordings are the ones the session list shows: those with a chunk in
//! the window, read from a day before it ([`EARLIER_HOURS`]), so a recording
//! that began just before the window counts under the width and screens its
//! first chunk carries, as its row does.

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::Deserialize;

use super::super::ClickHouseObservabilityStorage;
use super::super::custom_apps::escape_sql_literal;
use super::{EARLIER_HOURS, TABLE};
use crate::types::{ReplayFacet, ReplayFacets, ReplayQuery};

/// Values per facet. A list narrowed by the 101st person is rarer than the
/// size of a picker with a thousand.
const MAX_VALUES: u32 = 100;

#[derive(Debug, Deserialize, Row)]
struct FacetRow {
    value: String,
    label: String,
    sessions: u64,
}

/// The app's rows in one environment.
fn app_rows(query: &ReplayQuery) -> String {
    let env = if query.environment.is_empty() {
        "production"
    } else {
        &query.environment
    };
    format!(
        "org_id = '{org}' AND app_id = '{app}' AND environment = '{env}'",
        org = escape_sql_literal(&query.org_id),
        app = escape_sql_literal(&query.app_id),
        env = escape_sql_literal(env),
    )
}

/// The chunks counted: from a day before the window, of recordings with a
/// chunk in it.
fn scope(query: &ReplayQuery) -> String {
    let hours = query.hours.max(1);
    format!(
        "{app} AND timestamp >= now() - INTERVAL {lookback} HOUR \
         AND recording_id IN (SELECT recording_id FROM {TABLE} \
         WHERE {app} AND timestamp >= now() - INTERVAL {hours} HOUR)",
        app = app_rows(query),
        lookback = hours.saturating_add(EARLIER_HOURS),
    )
}

/// One facet: `value` is an expression over a chunk row (after `join`, an
/// `ARRAY JOIN` or nothing) and `label` an aggregate of one, kept where `keep`
/// holds.
fn facet_sql(query: &ReplayQuery, value: &str, label: &str, join: &str, keep: &str) -> String {
    format!(
        "SELECT {value} AS value, {label} AS label, uniqExact(recording_id) AS sessions \
         FROM {TABLE} {join} WHERE {scope} AND {keep} \
         GROUP BY value ORDER BY sessions DESC, value LIMIT {MAX_VALUES}",
        scope = scope(query),
    )
}

pub(super) fn people_sql(query: &ReplayQuery) -> String {
    facet_sql(query, "user_id", "any(user_email)", "", "user_id != ''")
}

pub(super) fn screens_sql(query: &ReplayQuery) -> String {
    facet_sql(query, "p", "any(p)", "ARRAY JOIN paths AS p", "p != ''")
}

/// The bands of `DeviceBand`, from the width a chunk's page reported (only a
/// chunk that opened a page carries one).
pub(super) fn devices_sql(query: &ReplayQuery) -> String {
    let band = "multiIf(viewport_width < 600, 'phone', viewport_width < 1200, 'tablet', 'desk')";
    facet_sql(
        query,
        band,
        &format!("any({band})"),
        "",
        "viewport_width > 0",
    )
}

pub(super) fn versions_sql(query: &ReplayQuery) -> String {
    facet_sql(query, "build_id", "any(build_id)", "", "build_id != ''")
}

pub(super) fn tags_sql(query: &ReplayQuery) -> String {
    facet_sql(query, "t", "any(t)", "ARRAY JOIN tags AS t", "t != ''")
}

async fn read(
    storage: &ClickHouseObservabilityStorage,
    sql: String,
) -> Result<Vec<ReplayFacet>, OxyError> {
    let rows = storage
        .read_client()
        .query(&sql)
        .fetch_all::<FacetRow>()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse replay facets failed: {e}")))?;
    Ok(rows
        .into_iter()
        .map(|r| ReplayFacet {
            value: r.value,
            label: r.label,
            sessions: r.sessions,
        })
        .collect())
}

pub(crate) async fn facets(
    storage: &ClickHouseObservabilityStorage,
    query: &ReplayQuery,
) -> Result<ReplayFacets, OxyError> {
    let (people, screens, devices, versions, tags) = tokio::try_join!(
        read(storage, people_sql(query)),
        read(storage, screens_sql(query)),
        read(storage, devices_sql(query)),
        read(storage, versions_sql(query)),
        read(storage, tags_sql(query)),
    )?;
    Ok(ReplayFacets {
        people,
        screens,
        devices,
        versions,
        tags,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query() -> ReplayQuery {
        ReplayQuery {
            org_id: "o'rg".into(),
            app_id: "a".into(),
            hours: 168,
            ..Default::default()
        }
    }

    #[test]
    fn every_facet_counts_recordings_in_the_window_and_environment() {
        for sql in [
            people_sql(&query()),
            screens_sql(&query()),
            devices_sql(&query()),
            versions_sql(&query()),
            tags_sql(&query()),
        ] {
            assert!(sql.contains("uniqExact(recording_id) AS sessions"), "{sql}");
            assert!(sql.contains("environment = 'production'"), "{sql}");
            assert!(sql.contains("INTERVAL 168 HOUR"), "{sql}");
            assert!(sql.contains("org_id = 'o''rg'"), "{sql}");
            assert!(sql.contains("LIMIT 100"), "{sql}");
        }
    }

    #[test]
    fn a_person_reads_as_their_email_and_a_band_as_its_name() {
        assert!(people_sql(&query()).contains("any(user_email) AS label"));
        let devices = devices_sql(&query());
        assert!(devices.contains("viewport_width < 600, 'phone'"));
        assert!(devices.contains("viewport_width > 0"));
        assert!(tags_sql(&query()).contains("ARRAY JOIN tags AS t"));
    }

    /// A recording that began a day before the window and is still recording
    /// counts under the width its first chunk carried; one that ended before
    /// the window does not count at all (#45).
    #[test]
    fn a_facet_counts_the_windows_recordings_from_a_day_before_it() {
        let sql = devices_sql(&query());
        assert!(sql.contains("timestamp >= now() - INTERVAL 192 HOUR AND recording_id IN (SELECT recording_id FROM custom_app_replay_chunks WHERE org_id = 'o''rg' AND app_id = 'a' AND environment = 'production' AND timestamp >= now() - INTERVAL 168 HOUR)"), "{sql}");
    }
}
