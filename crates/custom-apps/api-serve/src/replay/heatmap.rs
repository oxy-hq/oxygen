//! Heatmaps and the live view, read from the session-replay index.
//!
//! - `GET /customer-apps/{org}/{app}/heatmap/screens?device=&hours=` — the
//!   screens people clicked on, busiest first.
//! - `GET /customer-apps/{org}/{app}/heatmap?path=&device=&hours=` — one
//!   screen's click grid, its most-clicked elements, how far down people got,
//!   and a recording to draw the page from. The grid is drawn in one region
//!   (`scroller`); the answer also says how many clicks there were in all
//!   (`totalClicks`), how many the grid draws (`drawnClicks`), how many were on
//!   fixed bars (`viewportClicks`, never drawn) and the busiest regions, so the
//!   console can say what the map leaves out.
//! - `GET /customer-apps/{org}/{app}/replays/live` — who is in the app now:
//!   every recording whose last chunk arrived in the last minute.
//!
//! Same gate as the recordings (`replay::read`): app admins only. Only apps
//! that turned `insights.replay` on have anything here; the console says so.

use axum::Json;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use oxy_observability::{DeviceBand, HeatmapData, HeatmapQuery};
use serde::Deserialize;

use super::environment::admitted_environment;
use super::read::admin_gate;
use super::read::insights_or_501;
use crate::insights_http::error_response;
use oxy_observability::AppKey;

const MAX_HOURS: u32 = 24 * 30;
const DEFAULT_HOURS: u32 = 24 * 7;

#[derive(Deserialize)]
pub struct HeatmapParams {
    path: Option<String>,
    device: Option<String>,
    hours: Option<u32>,
    environment: Option<String>,
}

#[derive(Deserialize)]
pub struct LiveParams {
    environment: Option<String>,
}

pub(super) fn band_of(raw: Option<&str>) -> Result<DeviceBand, Response> {
    match raw.unwrap_or("any") {
        "any" | "" => Ok(DeviceBand::Any),
        "phone" => Ok(DeviceBand::Phone),
        "tablet" => Ok(DeviceBand::Tablet),
        "desk" => Ok(DeviceBand::Desk),
        _ => Err(error_response(
            StatusCode::BAD_REQUEST,
            "device must be any, phone, tablet or desk",
        )),
    }
}

/// A screen as stored (`super::screens`): a path starting with `/`, bounded,
/// with no hash. It may carry the build's screen parameters
/// (`/?module=tasks`); it is only ever compared with stored screens.
pub(super) fn screen_of(raw: Option<&str>) -> Result<String, Response> {
    let path = raw.unwrap_or_default();
    if path.starts_with('/')
        && path.chars().count() <= super::screens::MAX_SCREEN_LEN
        && !path.contains('#')
    {
        Ok(path.to_string())
    } else {
        Err(error_response(
            StatusCode::BAD_REQUEST,
            "path must be a screen such as /checklists or /?module=tasks",
        ))
    }
}

async fn query_of(
    headers: &HeaderMap,
    org_slug: &str,
    app_slug: &str,
    p: HeatmapParams,
    needs_path: bool,
) -> Result<HeatmapQuery, Response> {
    let outcome = admin_gate(headers, org_slug, app_slug).await?;
    let environment = admitted_environment(&outcome, p.environment).await?;
    let band = band_of(p.device.as_deref())?;
    let path = if needs_path {
        screen_of(p.path.as_deref())?
    } else {
        String::new()
    };
    Ok(HeatmapQuery {
        org_id: outcome.app.org_id.to_string(),
        app_id: outcome.app.id.to_string(),
        environment,
        hours: p.hours.unwrap_or(DEFAULT_HOURS).clamp(1, MAX_HOURS),
        path,
        band,
    })
}

pub async fn heatmap_screens(
    Path((org_slug, app_slug)): Path<(String, String)>,
    Query(p): Query<HeatmapParams>,
    headers: HeaderMap,
) -> Response {
    let query = match query_of(&headers, &org_slug, &app_slug, p, false).await {
        Ok(q) => q,
        Err(r) => return r,
    };
    let store = match insights_or_501() {
        Ok(s) => s,
        Err(r) => return r,
    };
    match store.heatmap_screens(&query).await {
        Ok(screens) => {
            let screens: Vec<serde_json::Value> = screens
                .into_iter()
                .map(|s| serde_json::json!({ "path": s.path, "clicks": s.clicks, "sessions": s.sessions }))
                .collect();
            Json(serde_json::json!({ "screens": screens })).into_response()
        }
        Err(e) => {
            tracing::warn!("heatmap screens failed for app {}: {e}", query.app_id);
            error_response(StatusCode::BAD_GATEWAY, "heatmap query failed")
        }
    }
}

pub async fn heatmap(
    Path((org_slug, app_slug)): Path<(String, String)>,
    Query(p): Query<HeatmapParams>,
    headers: HeaderMap,
) -> Response {
    let query = match query_of(&headers, &org_slug, &app_slug, p, true).await {
        Ok(q) => q,
        Err(r) => return r,
    };
    let store = match insights_or_501() {
        Ok(s) => s,
        Err(r) => return r,
    };
    match store.heatmap(&query).await {
        Ok(h) => Json(heatmap_json(&query.path, h)).into_response(),
        Err(e) => {
            tracing::warn!("heatmap failed for app {}: {e}", query.app_id);
            error_response(StatusCode::BAD_GATEWAY, "heatmap query failed")
        }
    }
}

fn heatmap_json(path: &str, h: HeatmapData) -> serde_json::Value {
    serde_json::json!({
        "path": path,
        "columns": h.columns,
        "rowPx": h.row_px,
        "cells": h.cells.iter().map(|c| serde_json::json!({ "x": c.x, "y": c.y, "count": c.count })).collect::<Vec<_>>(),
        "elements": h.elements.iter().map(|e| serde_json::json!({
            "element": e.element,
            "clicks": e.clicks,
            "drawnClicks": e.drawn_clicks,
            "sessions": e.sessions,
        })).collect::<Vec<_>>(),
        "scrollReports": h.scroll_reports,
        "scrollReach": h.scroll_reach,
        "sample": h.sample.map(|s| serde_json::json!({ "recordingId": s.recording_id, "atMs": s.at_ms })),
        // The region the cells are placed in, or "" for the document: the
        // console expands it in the replay before drawing.
        "scroller": h.scroller,
        "totalClicks": h.total_clicks,
        "drawnClicks": h.drawn_clicks,
        "viewportClicks": h.viewport_clicks,
        "regions": h.regions.iter().map(|r| serde_json::json!({ "scroller": r.scroller, "clicks": r.clicks })).collect::<Vec<_>>(),
    })
}

pub async fn live(
    Path((org_slug, app_slug)): Path<(String, String)>,
    Query(p): Query<LiveParams>,
    headers: HeaderMap,
) -> Response {
    let outcome = match admin_gate(&headers, &org_slug, &app_slug).await {
        Ok(o) => o,
        Err(r) => return r,
    };
    let environment = match admitted_environment(&outcome, p.environment).await {
        Ok(e) => e,
        Err(r) => return r,
    };
    let store = match insights_or_501() {
        Ok(s) => s,
        Err(r) => return r,
    };
    let (org, app) = (outcome.app.org_id.to_string(), outcome.app.id.to_string());
    match store
        .live_replays(
            AppKey {
                org_id: &org,
                app_id: &app,
            },
            &environment,
        )
        .await
    {
        Ok(rows) => super::people::live_response(rows).await,
        Err(e) => {
            tracing::warn!("live view failed for app {}: {e}", outcome.app.id);
            error_response(StatusCode::BAD_GATEWAY, "live query failed")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_is_a_path_with_at_most_its_screen_parameters() {
        assert_eq!(
            screen_of(Some("/checklists")).ok().as_deref(),
            Some("/checklists")
        );
        assert_eq!(
            screen_of(Some("/?module=tasks")).ok().as_deref(),
            Some("/?module=tasks")
        );
        assert!(screen_of(Some("checklists")).is_err());
        assert!(screen_of(Some("/a#top")).is_err());
        assert!(screen_of(Some(&format!("/{}", "a".repeat(300)))).is_err());
        assert!(screen_of(None).is_err());
    }

    /// The console says "Showing 40 of 100 clicks: 45 in other regions, 15 on
    /// fixed bars" from these fields; each element says how many of its
    /// clicks the map draws.
    #[test]
    fn a_heatmap_says_what_its_map_leaves_out() {
        use oxy_observability::{HeatmapElement, HeatmapRegion};
        let h = HeatmapData {
            scroller: "main.list".into(),
            total_clicks: 100,
            drawn_clicks: 40,
            viewport_clicks: 15,
            regions: vec![
                HeatmapRegion {
                    scroller: "main.list".into(),
                    clicks: 40,
                },
                HeatmapRegion {
                    scroller: "aside".into(),
                    clicks: 45,
                },
            ],
            elements: vec![HeatmapElement {
                element: "button.save".into(),
                clicks: 12,
                drawn_clicks: 9,
                sessions: 4,
            }],
            ..Default::default()
        };
        let json = heatmap_json("/temps", h);
        assert_eq!(
            (
                &json["totalClicks"],
                &json["drawnClicks"],
                &json["viewportClicks"]
            ),
            (
                &serde_json::json!(100),
                &serde_json::json!(40),
                &serde_json::json!(15)
            )
        );
        assert_eq!(
            json["regions"][1],
            serde_json::json!({ "scroller": "aside", "clicks": 45 })
        );
        assert_eq!(json["elements"][0]["drawnClicks"], 9);
        assert_eq!(json["scroller"], "main.list");
    }

    #[test]
    fn devices_are_the_three_bands() {
        assert!(matches!(band_of(None), Ok(DeviceBand::Any)));
        assert!(matches!(band_of(Some("tablet")), Ok(DeviceBand::Tablet)));
        assert!(band_of(Some("watch")).is_err());
    }
}
