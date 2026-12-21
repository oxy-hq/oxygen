//! Heatmaps, read from the session-replay index.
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
//!
//! A click is placed in the region it scrolled with (`click_sc`: a CSS
//! selector, or empty for the document). The map draws one region, the
//! busiest, and says how many of the screen's clicks it leaves out: those in
//! other regions, and those on fixed bars ([`VIEWPORT_SCROLLER`]), whose
//! viewport coordinates have no place on any page and which are never drawn.

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::Deserialize;

use super::ClickHouseObservabilityStorage;
use super::custom_apps::{BindParams, escape_sql_literal};
use super::replays::TABLE;
use crate::types::{
    DeviceBand, HeatmapCell, HeatmapData, HeatmapElement, HeatmapQuery, HeatmapRegion,
    HeatmapSample, HeatmapScreen, VIEWPORT_SCROLLER,
};

/// Grid of the click map: 100 columns across the page, 16 px rows down it.
const GRID_COLUMNS: i64 = 100;
const GRID_ROW_PX: i64 = 16;
/// Cells returned. A page with more distinct cells than this is drawn from its
/// busiest ones, which are the ones a heatmap is read for.
const MAX_CELLS: u32 = 4_000;
const MAX_ELEMENTS: u32 = 25;
const MAX_SCREENS: u32 = 50;
/// Regions named in a response, busiest first; fixed bars are not one.
const MAX_REGIONS: usize = 5;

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
        "SELECT recording_id, cp AS path, cx AS x, cy AS y, cdw AS dw, cdh AS dh, cel AS el, cms AS ms, cvw AS vw, csc AS sc \
         FROM {chunks} \
         ARRAY JOIN click_paths AS cp, click_x AS cx, click_y AS cy, click_vw AS cvw, \
                    click_dw AS cdw, click_dh AS cdh, click_el AS cel, click_ms AS cms, \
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

/// The screen's clicks per region, each row with the screen's total (a window
/// sum over the groups, in the same scan). Fixed bars sort first whatever
/// their count, so they are never cut, then the busiest regions: one read
/// names the region the cells are drawn in and everything the map leaves out.
/// Not `WITH TOTALS`: the row format the client reads drops the totals row.
/// The fixed-bar flag is a column of the inner query because ClickHouse's
/// older analyzer cannot order a windowed result by an expression.
pub(super) fn regions_sql(query: &HeatmapQuery) -> String {
    format!(
        "SELECT sc, n, sum(n) OVER () AS total FROM (\
           SELECT sc, count() AS n, sc = '{VIEWPORT_SCROLLER}' AS fixed \
           FROM ({clicks}) GROUP BY sc\
         ) ORDER BY fixed DESC, n DESC, sc LIMIT {limit}",
        clicks = clicks_of_screen(query),
        limit = MAX_REGIONS + 1,
    )
}

/// The busiest elements over every region; `drawn_clicks` is how many of an
/// element's clicks are on the map.
pub(super) fn elements_sql(query: &HeatmapQuery) -> String {
    format!(
        "SELECT el, count() AS n, uniqExact(recording_id) AS sessions, \
         countIf(sc = {{scroller:String}}) AS drawn_clicks \
         FROM ({clicks}) WHERE el != '' GROUP BY el ORDER BY n DESC LIMIT {MAX_ELEMENTS}",
        clicks = clicks_of_screen(query),
    )
}

/// The recording the console draws the page from: the one whose drawn region
/// was tallest when clicked, so the most clicks fall on the page, then the
/// newest of those.
pub(super) fn sample_sql(query: &HeatmapQuery) -> String {
    format!(
        "SELECT recording_id, ms FROM ({clicks}) WHERE sc = {{scroller:String}} \
         ORDER BY dh DESC, ms DESC LIMIT 1",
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
struct RegionRow {
    sc: String,
    n: u64,
    total: u64,
}

#[derive(Debug, Deserialize, Row)]
struct ElementRow {
    el: String,
    n: u64,
    sessions: u64,
    drawn_clicks: u64,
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

pub(super) fn failed(what: &str) -> impl Fn(clickhouse::error::Error) -> OxyError + '_ {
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

/// How a screen's clicks fall into regions: the one the map draws, and what
/// it leaves out.
#[derive(Debug, Default, PartialEq)]
struct Regions {
    /// The busiest region that is not a fixed bar, or "" for the document
    /// (also when there is none).
    scroller: String,
    total: u64,
    /// The drawn region's clicks.
    drawn: u64,
    /// Clicks on fixed bars.
    viewport: u64,
    /// The busiest regions, `scroller` first; never a fixed bar.
    top: Vec<HeatmapRegion>,
}

/// [`Regions`] from [`regions_sql`]'s rows. A fixed bar is never the drawn
/// region, even when it had the most clicks: its x/y are the viewport's.
fn regions_of(rows: Vec<RegionRow>) -> Regions {
    let total = rows.first().map_or(0, |r| r.total);
    let (fixed, placed): (Vec<RegionRow>, Vec<RegionRow>) =
        rows.into_iter().partition(|r| r.sc == VIEWPORT_SCROLLER);
    let top: Vec<HeatmapRegion> = placed
        .into_iter()
        .take(MAX_REGIONS)
        .map(|r| HeatmapRegion {
            scroller: r.sc,
            clicks: r.n,
        })
        .collect();
    Regions {
        scroller: top.first().map(|r| r.scroller.clone()).unwrap_or_default(),
        total,
        drawn: top.first().map_or(0, |r| r.clicks),
        viewport: fixed.iter().map(|r| r.n).sum(),
        top,
    }
}

/// The rows of the four reads that follow the regions.
struct Reads {
    cells: Vec<CellRow>,
    elements: Vec<ElementRow>,
    sample: Vec<SampleRow>,
    depths: Vec<DepthRow>,
}

pub(super) async fn heatmap(
    storage: &ClickHouseObservabilityStorage,
    query: &HeatmapQuery,
) -> Result<HeatmapData, OxyError> {
    let path = [("path", query.path.as_str())];
    let found = rows(storage, &regions_sql(query), &path, "regions").await?;
    let regions = regions_of(found);
    let in_scroller = [
        ("path", query.path.as_str()),
        ("scroller", regions.scroller.as_str()),
    ];
    // Four reads that need nothing from each other but the scroller: at once.
    let (cells_sql, elements_sql, sample_sql, scroll_sql) = (
        cells_sql(query),
        elements_sql(query),
        sample_sql(query),
        scroll_sql(query),
    );
    let (cells, elements, sample, depths) = tokio::try_join!(
        rows(storage, &cells_sql, &in_scroller, "cells"),
        rows(storage, &elements_sql, &in_scroller, "elements"),
        rows(storage, &sample_sql, &in_scroller, "sample"),
        rows(storage, &scroll_sql, &path, "scroll"),
    )?;
    let reads = Reads {
        cells,
        elements,
        sample,
        depths,
    };
    Ok(assemble(reads, regions))
}

fn element_of(e: ElementRow) -> HeatmapElement {
    HeatmapElement {
        element: e.el,
        clicks: e.n,
        sessions: e.sessions,
        drawn_clicks: e.drawn_clicks,
    }
}

/// The response, from the rows each read returned.
fn assemble(reads: Reads, regions: Regions) -> HeatmapData {
    let depths: Vec<u8> = reads.depths.into_iter().map(|d| d.depth).collect();
    HeatmapData {
        columns: GRID_COLUMNS as u32,
        row_px: GRID_ROW_PX as u32,
        cells: reads
            .cells
            .into_iter()
            .map(|c| HeatmapCell {
                x: c.gx,
                y: c.gy,
                count: c.n,
            })
            .collect(),
        elements: reads.elements.into_iter().map(element_of).collect(),
        scroll_reports: depths.len() as u64,
        scroll_reach: scroll_reach(&depths),
        sample: reads.sample.into_iter().next().map(|s| HeatmapSample {
            recording_id: s.recording_id,
            at_ms: s.ms,
        }),
        scroller: regions.scroller,
        total_clicks: regions.total,
        drawn_clicks: regions.drawn,
        viewport_clicks: regions.viewport,
        regions: regions.top,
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
        assert!(regions_sql(&q).contains("arrayResize(click_sc, length(click_paths), '')"));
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
            regions_sql(&q),
        ] {
            assert!(sql.contains("LIMIT 1 BY recording_id, seq"), "{sql}");
        }
    }

    fn region(sc: &str, n: u64, total: u64) -> RegionRow {
        RegionRow {
            sc: sc.into(),
            n,
            total,
        }
    }

    fn named(scroller: &str, clicks: u64) -> HeatmapRegion {
        HeatmapRegion {
            scroller: scroller.into(),
            clicks,
        }
    }

    /// One read names every region and the screen's total, fixed bars first
    /// so they are never cut by the limit (#9).
    #[test]
    fn one_read_counts_every_region_and_the_screen() {
        let sql = regions_sql(&query(DeviceBand::Any));
        assert!(sql.contains("sum(n) OVER () AS total"), "{sql}");
        assert!(sql.contains("sc = '@viewport' AS fixed FROM ("), "{sql}");
        assert!(sql.contains("GROUP BY sc)"), "{sql}");
        assert!(
            sql.ends_with(") ORDER BY fixed DESC, n DESC, sc LIMIT 6"),
            "{sql}"
        );
        assert!(!sql.contains("WITH TOTALS"), "the client never sees totals");
    }

    /// A fixed bar is counted but is never the drawn region, even when it
    /// had the most clicks (#27); the map says what it leaves out (#9).
    #[test]
    fn a_fixed_bar_is_counted_but_never_drawn() {
        let rows = vec![
            region(VIEWPORT_SCROLLER, 4, 8),
            region(".oxy-shell__main", 3, 8),
            region("", 1, 8),
        ];
        let regions = regions_of(rows);
        assert_eq!(regions.scroller, ".oxy-shell__main");
        assert_eq!((regions.total, regions.drawn, regions.viewport), (8, 3, 4));
        assert_eq!(regions.top, [named(".oxy-shell__main", 3), named("", 1)]);
    }

    /// Only fixed-bar clicks: nothing is drawn, everything is accounted for.
    #[test]
    fn a_screen_tapped_only_on_fixed_bars_draws_nothing() {
        let regions = regions_of(vec![region(VIEWPORT_SCROLLER, 5, 5)]);
        assert_eq!(regions.scroller, "");
        assert_eq!((regions.total, regions.drawn, regions.viewport), (5, 0, 5));
        assert!(regions.top.is_empty());
        assert_eq!(regions_of(Vec::new()), Regions::default());
    }

    /// At most five regions are named; the total still counts the rest.
    #[test]
    fn five_regions_are_named_and_the_rest_are_counted() {
        let rows = (0..6)
            .map(|i| region(&format!("#r{i}"), 10 - i, 60))
            .collect();
        let regions = regions_of(rows);
        assert_eq!(regions.top.len(), 5);
        assert_eq!(regions.top[0], named("#r0", 10));
        assert_eq!(regions.total, 60);
    }

    /// An element says how many of its clicks are on the map; the sample is
    /// the tallest page drawn (#9).
    #[test]
    fn an_element_counts_its_drawn_clicks_and_the_sample_is_the_tallest_page() {
        let q = query(DeviceBand::Any);
        assert!(elements_sql(&q).contains("countIf(sc = {scroller:String}) AS drawn_clicks"));
        assert!(sample_sql(&q).contains("ORDER BY dh DESC, ms DESC LIMIT 1"));
        assert!(sample_sql(&q).contains("click_dh AS cdh"));
    }
}
