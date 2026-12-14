//! Heatmaps and the live view, read from the session-replay index.
//!
//! Every chunk row carries the clicks and scroll depths its chunk held, as
//! parallel arrays (`click_*`, `scroll_*`), so a heatmap is one `ARRAY JOIN`
//! over rows the replay index already has: no second table, no second stream,
//! and the same 30-day retention.
//!
//! A heatmap is per screen and per **device band** of the viewport width:
//! phone (< 600 px), tablet (600–1199) and desk (≥ 1200). A responsive page lays
//! out differently in each, so clicks from a phone drawn over a desk layout land
//! on the wrong elements. Click x is kept as a share of the document's width
//! (so a 1280 and a 1440 desk still line up); y stays in CSS pixels, which is
//! what a page's height is measured in.

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::Deserialize;

use super::ClickHouseObservabilityStorage;
use super::custom_apps::{BindParams, escape_sql_literal};
use super::replays::TABLE;
use crate::types::{
    DeviceBand, HeatmapCell, HeatmapData, HeatmapElement, HeatmapQuery, HeatmapSample,
    HeatmapScreen, LiveReplay,
};

/// Grid of the click map: 100 columns across the page, 16 px rows down it.
const GRID_COLUMNS: i64 = 100;
const GRID_ROW_PX: i64 = 16;
/// Cells returned. A page with more distinct cells than this is drawn from its
/// busiest ones, which are the ones a heatmap is read for.
const MAX_CELLS: u32 = 4_000;
const MAX_ELEMENTS: u32 = 25;
const MAX_SCREENS: u32 = 50;
/// A recording whose last chunk arrived within this is "in the app now".
/// Chunks come every 5 s and the index is written every 15 s, so anything
/// tighter would flicker people in and out.
const LIVE_WINDOW_SECS: u32 = 60;

pub(super) fn band_clause(band: DeviceBand, column: &str) -> String {
    match band {
        DeviceBand::Phone => format!(" AND {column} < 600"),
        DeviceBand::Tablet => format!(" AND {column} >= 600 AND {column} < 1200"),
        DeviceBand::Desk => format!(" AND {column} >= 1200"),
        DeviceBand::Any => String::new(),
    }
}

fn scope(query: &HeatmapQuery) -> String {
    let env = if query.environment.is_empty() {
        "production"
    } else {
        &query.environment
    };
    format!(
        "org_id = '{org}' AND app_id = '{app}' AND environment = '{env}' \
         AND timestamp >= now() - INTERVAL {hours} HOUR",
        org = escape_sql_literal(&query.org_id),
        app = escape_sql_literal(&query.app_id),
        env = escape_sql_literal(env),
        hours = query.hours.max(1),
    )
}

/// The index rows in scope, one per chunk: a retried chunk wrote two rows,
/// and counting both would double its clicks and scroll reports, as every
/// other replay read avoids with the same `LIMIT 1 BY`.
fn chunks_in_scope(query: &HeatmapQuery) -> String {
    format!(
        "(SELECT * FROM {TABLE} WHERE {scope} \
         ORDER BY timestamp DESC LIMIT 1 BY recording_id, seq)",
        scope = scope(query),
    )
}

/// The click rows of one screen in one band, as a subquery.
fn clicks_of_screen(query: &HeatmapQuery) -> String {
    format!(
        "SELECT recording_id, cp AS path, cx AS x, cy AS y, cdw AS dw, cel AS el, cms AS ms, cvw AS vw, csc AS sc \
         FROM {chunks} \
         ARRAY JOIN click_paths AS cp, click_x AS cx, click_y AS cy, click_vw AS cvw, \
                    click_dw AS cdw, click_el AS cel, click_ms AS cms, \
                    arrayResize(click_sc, length(click_paths), '') AS csc \
         WHERE cp = {{path:String}}{band}",
        chunks = chunks_in_scope(query),
        band = band_clause(query.band, "cvw"),
    )
}

pub(super) fn cells_sql(query: &HeatmapQuery) -> String {
    format!(
        "SELECT toInt64(intDiv(x * {GRID_COLUMNS}, greatest(dw, 1))) AS gx, \
         toInt64(intDiv(y, {GRID_ROW_PX})) AS gy, count() AS n \
         FROM ({clicks}) WHERE sc = {{scroller:String}} \
         GROUP BY gx, gy ORDER BY n DESC LIMIT {MAX_CELLS}",
        clicks = clicks_of_screen(query),
    )
}

/// The region most of this screen's clicks were placed in: the cells are
/// drawn in its coordinates, so only its clicks are counted there.
pub(super) fn scroller_sql(query: &HeatmapQuery) -> String {
    format!(
        "SELECT sc, count() AS n FROM ({clicks}) GROUP BY sc ORDER BY n DESC LIMIT 1",
        clicks = clicks_of_screen(query),
    )
}

pub(super) fn elements_sql(query: &HeatmapQuery) -> String {
    format!(
        "SELECT el, count() AS n, uniqExact(recording_id) AS sessions \
         FROM ({clicks}) WHERE el != '' GROUP BY el ORDER BY n DESC LIMIT {MAX_ELEMENTS}",
        clicks = clicks_of_screen(query),
    )
}

pub(super) fn sample_sql(query: &HeatmapQuery) -> String {
    format!(
        "SELECT recording_id, ms FROM ({clicks}) WHERE sc = {{scroller:String}} \
         ORDER BY ms DESC LIMIT 1",
        clicks = clicks_of_screen(query),
    )
}

/// How far down the screen each visit got, one row per report, newest first.
pub(super) fn scroll_sql(query: &HeatmapQuery) -> String {
    format!(
        "SELECT toUInt8(sd) AS depth FROM {chunks} \
         ARRAY JOIN scroll_paths AS sp, scroll_depth AS sd, scroll_vw AS svw \
         WHERE sp = {{path:String}}{band} \
         ORDER BY timestamp DESC LIMIT 10000",
        chunks = chunks_in_scope(query),
        band = band_clause(query.band, "svw"),
    )
}

pub(super) fn screens_sql(query: &HeatmapQuery) -> String {
    format!(
        "SELECT cp AS path, count() AS clicks, uniqExact(recording_id) AS sessions \
         FROM {chunks} ARRAY JOIN click_paths AS cp, click_vw AS cvw \
         WHERE 1{band} GROUP BY cp ORDER BY clicks DESC LIMIT {MAX_SCREENS}",
        chunks = chunks_in_scope(query),
        band = band_clause(query.band, "cvw"),
    )
}

#[derive(Debug, Deserialize, Row)]
struct CellRow {
    gx: i64,
    gy: i64,
    n: u64,
}

#[derive(Debug, Deserialize, Row)]
struct ScrollerRow {
    sc: String,
    #[allow(dead_code)]
    n: u64,
}

#[derive(Debug, Deserialize, Row)]
struct ElementRow {
    el: String,
    n: u64,
    sessions: u64,
}

#[derive(Debug, Deserialize, Row)]
struct SampleRow {
    recording_id: String,
    ms: i64,
}

#[derive(Debug, Deserialize, Row)]
struct DepthRow {
    depth: u8,
}

#[derive(Debug, Deserialize, Row)]
struct ScreenRow {
    path: String,
    clicks: u64,
    sessions: u64,
}

fn failed(what: &str) -> impl Fn(clickhouse::error::Error) -> OxyError + '_ {
    move |e| OxyError::RuntimeError(format!("ClickHouse heatmap {what} failed: {e}"))
}

/// Share of visits that reached each tenth of the page: `reach[i]` is the share
/// whose deepest point was at or past `(i + 1) * 10` %. Pure, so the shape a
/// chart is drawn from is testable.
pub fn scroll_reach(depths: &[u8]) -> Vec<f64> {
    if depths.is_empty() {
        return vec![0.0; 10];
    }
    let total = depths.len() as f64;
    (1..=10)
        .map(|band| {
            let floor = band * 10;
            depths.iter().filter(|d| u32::from(**d) >= floor).count() as f64 / total
        })
        .collect()
}

/// One read's rows, with its parameters bound and its failure named.
async fn rows<R>(
    storage: &ClickHouseObservabilityStorage,
    sql: &str,
    params: &[(&'static str, &str)],
    what: &str,
) -> Result<Vec<R>, OxyError>
where
    R: clickhouse::RowOwned + clickhouse::RowRead,
{
    storage
        .read_client()
        .query(sql)
        .params(params)
        .fetch_all::<R>()
        .await
        .map_err(failed(what))
}

/// The region most of the screen's clicks were placed in, or "" for the
/// document.
async fn dominant_scroller(
    storage: &ClickHouseObservabilityStorage,
    query: &HeatmapQuery,
) -> Result<String, OxyError> {
    let path = [("path", query.path.as_str())];
    let found: Vec<ScrollerRow> = rows(storage, &scroller_sql(query), &path, "scroller").await?;
    Ok(found.into_iter().next().map(|r| r.sc).unwrap_or_default())
}

pub(super) async fn heatmap(
    storage: &ClickHouseObservabilityStorage,
    query: &HeatmapQuery,
) -> Result<HeatmapData, OxyError> {
    let scroller = dominant_scroller(storage, query).await?;
    let path = [("path", query.path.as_str())];
    let in_scroller = [
        ("path", query.path.as_str()),
        ("scroller", scroller.as_str()),
    ];
    // Four reads that need nothing from each other but the scroller: at once.
    let (cells_sql, elements_sql, sample_sql, scroll_sql) = (
        cells_sql(query),
        elements_sql(query),
        sample_sql(query),
        scroll_sql(query),
    );
    let (cells, elements, sample, depths): (
        Vec<CellRow>,
        Vec<ElementRow>,
        Vec<SampleRow>,
        Vec<DepthRow>,
    ) = tokio::try_join!(
        rows(storage, &cells_sql, &in_scroller, "cells"),
        rows(storage, &elements_sql, &path, "elements"),
        rows(storage, &sample_sql, &in_scroller, "sample"),
        rows(storage, &scroll_sql, &path, "scroll"),
    )?;
    Ok(assemble(cells, elements, sample, depths, scroller))
}

/// The response, from the rows each read returned.
fn assemble(
    cells: Vec<CellRow>,
    elements: Vec<ElementRow>,
    sample: Vec<SampleRow>,
    depths: Vec<DepthRow>,
    scroller: String,
) -> HeatmapData {
    let depths: Vec<u8> = depths.into_iter().map(|d| d.depth).collect();
    HeatmapData {
        columns: GRID_COLUMNS as u32,
        row_px: GRID_ROW_PX as u32,
        cells: cells
            .into_iter()
            .map(|c| HeatmapCell {
                x: c.gx,
                y: c.gy,
                count: c.n,
            })
            .collect(),
        elements: elements
            .into_iter()
            .map(|e| HeatmapElement {
                element: e.el,
                clicks: e.n,
                sessions: e.sessions,
            })
            .collect(),
        scroll_reports: depths.len() as u64,
        scroll_reach: scroll_reach(&depths),
        sample: sample.into_iter().next().map(|s| HeatmapSample {
            recording_id: s.recording_id,
            at_ms: s.ms,
        }),
        scroller,
    }
}

pub(super) async fn screens(
    storage: &ClickHouseObservabilityStorage,
    query: &HeatmapQuery,
) -> Result<Vec<HeatmapScreen>, OxyError> {
    let rows = storage
        .read_client()
        .query(&screens_sql(query))
        .fetch_all::<ScreenRow>()
        .await
        .map_err(failed("screens"))?;
    Ok(rows
        .into_iter()
        .map(|r| HeatmapScreen {
            path: r.path,
            clicks: r.clicks,
            sessions: r.sessions,
        })
        .collect())
}

pub(super) fn live_sql(org_id: &str, app_id: &str, environment: &str) -> String {
    let env = if environment.is_empty() {
        "production"
    } else {
        environment
    };
    format!(
        "SELECT recording_id, any(user_id) AS user_id, any(user_email) AS user_email, \
         {started} AS started_at, {last} AS last_seen_at, \
         argMaxIf(paths[-1], seq, length(paths) > 0) AS current_path, \
         max(viewport_width) AS viewport_width \
         FROM {TABLE} \
         WHERE org_id = '{org}' AND app_id = '{app}' AND environment = '{env}' \
         AND timestamp >= now() - INTERVAL 6 HOUR \
         GROUP BY recording_id \
         HAVING max(timestamp) >= now() - INTERVAL {LIVE_WINDOW_SECS} SECOND \
         ORDER BY max(timestamp) DESC LIMIT 200",
        started = super::iso_utc("min(timestamp)"),
        last = super::iso_utc("max(timestamp)"),
        org = escape_sql_literal(org_id),
        app = escape_sql_literal(app_id),
        env = escape_sql_literal(env),
    )
}

#[derive(Debug, Deserialize, Row)]
struct LiveRow {
    recording_id: String,
    user_id: String,
    user_email: String,
    started_at: String,
    last_seen_at: String,
    current_path: String,
    viewport_width: u32,
}

pub(super) async fn live(
    storage: &ClickHouseObservabilityStorage,
    org_id: &str,
    app_id: &str,
    environment: &str,
) -> Result<Vec<LiveReplay>, OxyError> {
    let rows = storage
        .read_client()
        .query(&live_sql(org_id, app_id, environment))
        .fetch_all::<LiveRow>()
        .await
        .map_err(failed("live"))?;
    Ok(rows
        .into_iter()
        .map(|r| LiveReplay {
            recording_id: r.recording_id,
            user_id: r.user_id,
            user_email: r.user_email,
            started_at: r.started_at,
            last_seen_at: r.last_seen_at,
            current_path: r.current_path,
            viewport_width: r.viewport_width,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(band: DeviceBand) -> HeatmapQuery {
        HeatmapQuery {
            org_id: "o".into(),
            app_id: "a".into(),
            environment: String::new(),
            hours: 168,
            path: "/x' OR 1=1".into(),
            band,
        }
    }

    #[test]
    fn the_screen_is_bound_never_written() {
        for sql in [
            cells_sql(&query(DeviceBand::Any)),
            elements_sql(&query(DeviceBand::Any)),
            sample_sql(&query(DeviceBand::Any)),
            scroll_sql(&query(DeviceBand::Any)),
        ] {
            assert!(sql.contains("{path:String}"), "{sql}");
            assert!(!sql.contains("OR 1=1"), "{sql}");
        }
    }

    #[test]
    fn cells_are_drawn_in_one_scrollers_coordinates() {
        let q = query(DeviceBand::Any);
        assert!(cells_sql(&q).contains("WHERE sc = {scroller:String}"));
        assert!(sample_sql(&q).contains("WHERE sc = {scroller:String}"));
        // A row written before the column existed still joins.
        assert!(scroller_sql(&q).contains("arrayResize(click_sc, length(click_paths), '')"));
    }

    #[test]
    fn a_band_narrows_by_viewport_width() {
        assert!(cells_sql(&query(DeviceBand::Phone)).contains("cvw < 600"));
        assert!(cells_sql(&query(DeviceBand::Tablet)).contains("cvw >= 600 AND cvw < 1200"));
        assert!(scroll_sql(&query(DeviceBand::Desk)).contains("svw >= 1200"));
        assert!(!screens_sql(&query(DeviceBand::Any)).contains("cvw <"));
    }

    #[test]
    fn reach_counts_each_visit_in_every_band_it_passed() {
        let reach = scroll_reach(&[100, 50, 15, 0]);
        assert_eq!(reach.len(), 10);
        assert_eq!(reach[0], 0.75, "three of four got past 10 %");
        assert_eq!(reach[4], 0.5, "two of four got past 50 %");
        assert_eq!(reach[9], 0.25, "one of four reached the bottom");
        assert_eq!(scroll_reach(&[]), vec![0.0; 10]);
    }

    #[test]
    fn live_means_a_chunk_in_the_last_minute() {
        let sql = live_sql("o", "a", "");
        assert!(sql.contains("HAVING max(timestamp) >= now() - INTERVAL 60 SECOND"));
        assert!(sql.contains("environment = 'production'"));
    }

    /// A retried chunk wrote two index rows; every heatmap read counts it once.
    #[test]
    fn a_retried_chunk_is_counted_once_on_the_heatmap() {
        let q = query(DeviceBand::Any);
        for sql in [
            cells_sql(&q),
            elements_sql(&q),
            sample_sql(&q),
            scroll_sql(&q),
            screens_sql(&q),
            scroller_sql(&q),
        ] {
            assert!(sql.contains("LIMIT 1 BY recording_id, seq"), "{sql}");
        }
    }
}
