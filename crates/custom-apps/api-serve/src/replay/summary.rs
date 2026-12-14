//! What one recording chunk held, counted once at ingest so a session list is
//! an aggregate over index rows rather than a read of every recording.
//!
//! The events are rrweb's (<https://github.com/rrweb-io/rrweb>, `@rrweb/types`):
//! a numeric `type`, a millisecond `timestamp` and a `data` object. Only the few
//! shapes counted here are read; everything else passes through untouched to
//! storage and the player.
//!
//! Pure, so the counting is testable without a request, a store or a browser.

use serde_json::Value;

use super::screens::Screens;

/// `EventType` in `@rrweb/types`.
const META: u64 = 4;
const INCREMENTAL: u64 = 3;
const CUSTOM: u64 = 5;
/// `IncrementalSource.MouseInteraction`.
const SOURCE_MOUSE_INTERACTION: u64 = 2;
/// `MouseInteractions.Click`. A tap on a touch screen fires one too.
const INTERACTION_CLICK: u64 = 2;

/// Clicks this close together in time and space are one burst. Three in a
/// burst is a rage click: someone pressing a button that does not answer.
const RAGE_WINDOW_MS: i64 = 1_000;
const RAGE_RADIUS_PX: f64 = 32.0;
const RAGE_MIN_CLICKS: usize = 3;

/// Screens kept per chunk. A chunk covers a few seconds; more than this is a
/// redirect loop, and the list would only repeat it.
const MAX_PATHS: usize = 16;

/// The counts one chunk contributes to its recording.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ChunkSummary {
    pub events: u32,
    pub first_ms: i64,
    pub last_ms: i64,
    pub clicks: u32,
    pub rage_clicks: u32,
    pub errors: u32,
    pub network_errors: u32,
    pub navigations: u32,
    pub paths: Vec<String>,
    pub viewport_width: u32,
    /// Clicks nothing answered within a second (`points::dead_clicks_at`).
    pub dead_clicks: u32,
    /// Where clicks landed and how far down people got, for heatmaps.
    pub points: super::points::Points,
}

/// Count what `events` held. `screens` is the build's screen rule
/// ([`super::screens`]): a screen reads `/checklists`, not
/// `/customer-apps/acme/ops/checklists?id=7`.
pub fn summarize(events: &[Value], screens: &Screens<'_>) -> ChunkSummary {
    let mut out = ChunkSummary {
        events: events.len() as u32,
        ..Default::default()
    };
    let mut clicks: Vec<(i64, f64, f64)> = Vec::new();
    for event in events {
        let ts = event.get("timestamp").and_then(Value::as_i64).unwrap_or(0);
        if ts > 0 {
            out.first_ms = if out.first_ms == 0 {
                ts
            } else {
                out.first_ms.min(ts)
            };
            out.last_ms = out.last_ms.max(ts);
        }
        let data = event.get("data");
        match event.get("type").and_then(Value::as_u64) {
            Some(META) => {
                if let Some(href) = data.and_then(|d| d.get("href")).and_then(Value::as_str) {
                    push_path(&mut out.paths, &screens.of(href));
                }
                if let Some(width) = data.and_then(|d| d.get("width")).and_then(Value::as_u64) {
                    out.viewport_width = width.min(u32::MAX as u64) as u32;
                }
            }
            Some(INCREMENTAL) if is_click(data) => {
                out.clicks += 1;
                let d = data.expect("is_click checked data");
                let x = d.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = d.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                clicks.push((ts, x, y));
            }
            Some(CUSTOM) => count_custom(&mut out, data, screens),
            _ => {}
        }
    }
    out.rage_clicks = rage_bursts(&clicks);
    out.points = super::points::points(events, screens);
    out.dead_clicks = out.points.dead_clicks;
    out
}

fn is_click(data: Option<&Value>) -> bool {
    let Some(d) = data else { return false };
    d.get("source").and_then(Value::as_u64) == Some(SOURCE_MOUSE_INTERACTION)
        && d.get("type").and_then(Value::as_u64) == Some(INTERACTION_CLICK)
}

/// The platform recorder's own custom events (`replay.js`): a client-side
/// route change, an uncaught error, a finished network request.
fn count_custom(out: &mut ChunkSummary, data: Option<&Value>, screens: &Screens<'_>) {
    let Some(d) = data else { return };
    let payload = d.get("payload");
    match d.get("tag").and_then(Value::as_str) {
        Some("oxy-nav") => {
            out.navigations += 1;
            if let Some(path) = payload.and_then(|p| p.get("path")).and_then(Value::as_str) {
                push_path(&mut out.paths, &screens.of(path));
            }
        }
        Some("oxy-error") => out.errors += 1,
        Some("oxy-network") => {
            let status = payload
                .and_then(|p| p.get("status"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            // 0 is a request that never got an answer (offline, CORS, aborted).
            if status == 0 || status >= 400 {
                out.network_errors += 1;
            }
        }
        _ => {}
    }
}

/// How many rage bursts `clicks` (time, x, y) holds. A burst is a run of clicks
/// each within the window and radius of the one before; it counts once however
/// long it runs.
pub fn rage_bursts(clicks: &[(i64, f64, f64)]) -> u32 {
    let mut bursts = 0;
    let mut run = 1;
    for pair in clicks.windows(2) {
        let (t0, x0, y0) = pair[0];
        let (t1, x1, y1) = pair[1];
        let close = (t1 - t0).abs() <= RAGE_WINDOW_MS
            && ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt() <= RAGE_RADIUS_PX;
        if close {
            run += 1;
            if run == RAGE_MIN_CLICKS {
                bursts += 1;
            }
        } else {
            run = 1;
        }
    }
    bursts
}

fn push_path(paths: &mut Vec<String>, screen: &str) {
    if paths.len() < MAX_PATHS && paths.last().map(String::as_str) != Some(screen) {
        paths.push(screen.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BASE: &str = "/customer-apps/acme/ops/";

    fn click(ts: i64, x: f64, y: f64) -> Value {
        json!({ "type": 3, "timestamp": ts, "data": { "source": 2, "type": 2, "id": 9, "x": x, "y": y } })
    }

    #[test]
    fn counts_clicks_errors_failed_requests_and_screens() {
        let events = vec![
            json!({ "type": 4, "timestamp": 1000, "data": { "href": "https://h/customer-apps/acme/ops/checklists?id=7", "width": 1024, "height": 768 } }),
            json!({ "type": 2, "timestamp": 1001, "data": {} }),
            click(1200, 10.0, 10.0),
            json!({ "type": 5, "timestamp": 1300, "data": { "tag": "oxy-nav", "payload": { "path": "/customer-apps/acme/ops/temperature" } } }),
            json!({ "type": 5, "timestamp": 1400, "data": { "tag": "oxy-error", "payload": { "name": "TypeError" } } }),
            json!({ "type": 5, "timestamp": 1500, "data": { "tag": "oxy-network", "payload": { "status": 500 } } }),
            json!({ "type": 5, "timestamp": 1600, "data": { "tag": "oxy-network", "payload": { "status": 200 } } }),
            json!({ "type": 5, "timestamp": 1700, "data": { "tag": "oxy-network", "payload": { "status": 0 } } }),
        ];
        let s = summarize(&events, &Screens::new(BASE, &[]));
        assert_eq!(s.events, 8);
        assert_eq!((s.first_ms, s.last_ms), (1000, 1700));
        assert_eq!(s.clicks, 1);
        assert_eq!(s.errors, 1);
        assert_eq!(s.network_errors, 2);
        assert_eq!(s.navigations, 1);
        assert_eq!(s.paths, vec!["/checklists", "/temperature"]);
        assert_eq!(s.viewport_width, 1024);
    }

    #[test]
    fn a_screen_parameter_the_build_names_splits_one_path_into_screens() {
        let events = vec![
            json!({ "type": 4, "timestamp": 1000, "data": { "href": "https://h/customer-apps/acme/ops/?module=tasks&id=7", "width": 1024, "height": 768 } }),
            json!({ "type": 5, "timestamp": 1001, "data": { "tag": "oxy-nav", "payload": { "path": "/?module=tasks" } } }),
            json!({ "type": 5, "timestamp": 1300, "data": { "tag": "oxy-nav", "payload": { "path": "/?module=reports" } } }),
        ];
        let params = vec!["module".to_string()];
        let s = summarize(&events, &Screens::new(BASE, &params));
        assert_eq!(s.paths, vec!["/?module=tasks", "/?module=reports"]);
        let s = summarize(&events, &Screens::new(BASE, &[]));
        assert_eq!(s.paths, vec!["/"], "without the declaration, one screen");
    }

    #[test]
    fn three_fast_clicks_in_one_place_are_one_rage_burst() {
        let fast = [
            (0, 5.0, 5.0),
            (300, 8.0, 6.0),
            (600, 6.0, 9.0),
            (900, 5.0, 5.0),
        ];
        assert_eq!(rage_bursts(&fast), 1, "a long burst still counts once");
        let slow = [(0, 5.0, 5.0), (1500, 5.0, 5.0), (3000, 5.0, 5.0)];
        assert_eq!(rage_bursts(&slow), 0);
        let spread = [(0, 0.0, 0.0), (100, 200.0, 0.0), (200, 400.0, 0.0)];
        assert_eq!(rage_bursts(&spread), 0);
        let two = [
            (0, 0.0, 0.0),
            (100, 0.0, 0.0),
            (200, 0.0, 0.0),
            (5000, 0.0, 0.0),
            (5100, 0.0, 0.0),
            (5200, 0.0, 0.0),
        ];
        assert_eq!(rage_bursts(&two), 2);
    }

    #[test]
    fn a_repeated_screen_is_listed_once_in_a_row() {
        let events: Vec<Value> = (0..40)
            .map(|i| json!({ "type": 5, "timestamp": i, "data": { "tag": "oxy-nav", "payload": { "path": format!("/p{}", i / 2) } } }))
            .collect();
        let s = summarize(&events, &Screens::new(BASE, &[]));
        assert_eq!(s.paths.len(), MAX_PATHS);
        assert_eq!(s.paths[0], "/p0");
        assert_eq!(s.paths[1], "/p1");
    }
}
