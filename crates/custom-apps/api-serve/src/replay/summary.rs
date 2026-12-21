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

/// The recorder revision (`r` on a chunk) that judges rage itself and names
/// its own clicks: it sends one `oxy-rage` per burst, judged across chunk
/// boundaries and only for presses the page did not answer, and one
/// `oxy-click` per press a person made (a label's forwarded click and a
/// script's `click()` are not). A chunk without `r` is from the recorder before
/// it, and is counted from rrweb's clicks as it always was.
pub const JUDGING_REVISION: u32 = 2;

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
    /// Time the page was hidden: the `hiddenMs` of this chunk's
    /// `oxy-visibility` `visible` and `gone` events.
    pub hidden_ms: u32,
    /// This chunk's last `oxy-visibility` state, as
    /// `oxy_observability::replay_visibility` numbers it.
    pub visibility: u8,
}

/// Count what `events` held. `screens` is the build's screen rule
/// ([`super::screens`]): a screen reads `/checklists`, not
/// `/customer-apps/acme/ops/checklists?id=7`. `revision` is the chunk's `r`
/// (1 when absent): from [`JUDGING_REVISION`] on, clicks and rage are the
/// recorder's own.
pub fn summarize(events: &[Value], screens: &Screens<'_>, revision: u32) -> ChunkSummary {
    let mut out = ChunkSummary {
        events: events.len() as u32,
        ..Default::default()
    };
    let mut clicks: Vec<(i64, f64, f64)> = Vec::new();
    let mut own = OwnClicks::default();
    for event in events {
        let ts = event.get("timestamp").and_then(Value::as_i64).unwrap_or(0);
        note_time(&mut out, ts);
        let data = event.get("data");
        match event.get("type").and_then(Value::as_u64) {
            Some(META) => count_meta(&mut out, data, screens),
            Some(INCREMENTAL) if is_click(data) => clicks.push(click_at(ts, data)),
            Some(CUSTOM) => {
                count_custom(&mut out, data, screens);
                own.count(data);
            }
            _ => {}
        }
    }
    (out.clicks, out.rage_clicks) = if revision >= JUDGING_REVISION {
        (own.clicks, own.rage)
    } else {
        (clicks.len() as u32, rage_bursts(&clicks))
    };
    out.points = super::points::points(events, screens);
    out.dead_clicks = out.points.dead_clicks;
    out
}

/// The judging recorder's own counts: one `oxy-click` per press a person made,
/// one `oxy-rage` per burst.
#[derive(Default)]
struct OwnClicks {
    clicks: u32,
    rage: u32,
}

impl OwnClicks {
    fn count(&mut self, data: Option<&Value>) {
        match data.and_then(|d| d.get("tag")).and_then(Value::as_str) {
            Some("oxy-click") => self.clicks += 1,
            Some("oxy-rage") => self.rage += 1,
            _ => {}
        }
    }
}

/// Widen the chunk's first and last event times to `ts` (0 is no time).
fn note_time(out: &mut ChunkSummary, ts: i64) {
    if ts > 0 {
        out.first_ms = if out.first_ms == 0 {
            ts
        } else {
            out.first_ms.min(ts)
        };
        out.last_ms = out.last_ms.max(ts);
    }
}

/// A page load (`Meta`): its screen and viewport width.
fn count_meta(out: &mut ChunkSummary, data: Option<&Value>, screens: &Screens<'_>) {
    if let Some(href) = data.and_then(|d| d.get("href")).and_then(Value::as_str) {
        push_path(&mut out.paths, &screens.of(href));
    }
    if let Some(width) = data.and_then(|d| d.get("width")).and_then(Value::as_u64) {
        out.viewport_width = width.min(u32::MAX as u64) as u32;
    }
}

/// Where an rrweb click landed: `(time, x, y)`.
fn click_at(ts: i64, data: Option<&Value>) -> (i64, f64, f64) {
    let coord = |k: &str| data.and_then(|d| d.get(k)).and_then(Value::as_f64);
    (ts, coord("x").unwrap_or(0.0), coord("y").unwrap_or(0.0))
}

fn is_click(data: Option<&Value>) -> bool {
    let Some(d) = data else { return false };
    d.get("source").and_then(Value::as_u64) == Some(SOURCE_MOUSE_INTERACTION)
        && d.get("type").and_then(Value::as_u64) == Some(INTERACTION_CLICK)
}

/// The platform recorder's own custom events (`replay.js`): a client-side
/// route change, an uncaught error, a finished network request, the page
/// hidden or shown.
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
        Some("oxy-network") if failed_request(payload) => out.network_errors += 1,
        Some("oxy-visibility") => count_visibility(out, payload),
        _ => {}
    }
}

/// A request that failed: no answer (0: offline, CORS, aborted) or a 4xx/5xx.
/// One the page cancelled itself (`cancelled`: an abort soon after the start,
/// such as a search superseded by the next keystroke) is not a failure.
fn failed_request(payload: Option<&Value>) -> bool {
    let field = |k: &str| payload.and_then(|p| p.get(k));
    if field("cancelled") == Some(&Value::Bool(true)) {
        return false;
    }
    let status = field("status").and_then(Value::as_u64).unwrap_or(0);
    status == 0 || status >= 400
}

/// An `oxy-visibility` event: `hidden`, or `visible` / `gone` with the
/// `hiddenMs` the page was hidden for. The chunk keeps the sum of those times
/// and its last known state; an unknown state or a negative time is nothing.
fn count_visibility(out: &mut ChunkSummary, payload: Option<&Value>) {
    use oxy_observability::replay_visibility::{HIDDEN, VISIBLE};
    let field = |k: &str| payload.and_then(|p| p.get(k));
    let state = match field("state").and_then(Value::as_str) {
        Some("hidden") => HIDDEN,
        Some("gone") => HIDDEN,
        Some("visible") => VISIBLE,
        _ => return,
    };
    out.visibility = state;
    let hidden = field("hiddenMs").and_then(Value::as_f64).unwrap_or(0.0);
    if hidden.is_finite() && hidden > 0.0 {
        out.hidden_ms = out
            .hidden_ms
            .saturating_add(hidden.min(u32::MAX as f64) as u32);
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
        let s = summarize(&events, &Screens::new(BASE, &[]), 1);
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
        let s = summarize(&events, &Screens::new(BASE, &params), 1);
        assert_eq!(s.paths, vec!["/?module=tasks", "/?module=reports"]);
        let s = summarize(&events, &Screens::new(BASE, &[]), 1);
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
        let s = summarize(&events, &Screens::new(BASE, &[]), 1);
        assert_eq!(s.paths.len(), MAX_PATHS);
        assert_eq!(s.paths[0], "/p0");
        assert_eq!(s.paths[1], "/p1");
    }

    fn custom(tag: &str, ts: i64, payload: Value) -> Value {
        json!({ "type": 5, "timestamp": ts, "data": { "tag": tag, "payload": payload } })
    }

    /// The flush split a burst: one press in the chunk before, two in this one
    /// (production rec 26b07376 lost a burst that way). Counted per chunk from
    /// rrweb's clicks it is no burst; the judging recorder sent one `oxy-rage`
    /// for it, and its own `oxy-click` for each press.
    #[test]
    fn a_judging_recorder_counts_its_own_rage_bursts_across_a_flush() {
        let events = vec![
            click(100, 5.0, 5.0),
            custom("oxy-click", 100, json!({ "x": 5, "y": 5 })),
            click(400, 6.0, 5.0),
            custom("oxy-click", 400, json!({ "x": 6, "y": 5 })),
            custom("oxy-rage", 400, json!({ "x": 6, "y": 5, "n": 3 })),
        ];
        let judged = summarize(&events, &Screens::new(BASE, &[]), JUDGING_REVISION);
        assert_eq!((judged.clicks, judged.rage_clicks), (2, 1));
        let legacy = summarize(&events, &Screens::new(BASE, &[]), 1);
        assert_eq!(
            (legacy.clicks, legacy.rage_clicks),
            (2, 0),
            "a chunk from the older recorder keeps the old count"
        );
    }

    /// A tap on a label fires two rrweb clicks (the label's, then the one it
    /// forwards to its input, same point and time). The judging recorder sends
    /// one `oxy-click`, and that is the count.
    #[test]
    fn a_label_tap_is_one_click_from_a_judging_recorder() {
        let events = vec![
            click(1_000, 114.0, 499.0),
            click(1_000, 114.0, 499.0),
            custom(
                "oxy-click",
                1_000,
                json!({ "x": 114, "y": 499, "el": "label" }),
            ),
        ];
        let judged = summarize(&events, &Screens::new(BASE, &[]), JUDGING_REVISION);
        assert_eq!(judged.clicks, 1);
        assert_eq!(summarize(&events, &Screens::new(BASE, &[]), 1).clicks, 2);
    }

    /// Hidden time is what the page said it was hidden for; the chunk keeps its
    /// last state, so a chunk that ends hidden says so.
    #[test]
    fn hidden_time_and_the_last_visibility_are_kept() {
        let screens = Screens::new(BASE, &[]);
        let vis = |ts: i64, payload: Value| custom("oxy-visibility", ts, payload);
        let events = vec![
            vis(1, json!({ "state": "hidden" })),
            vis(2, json!({ "state": "visible", "hiddenMs": 5_000 })),
            vis(3, json!({ "state": "hidden" })),
            vis(4, json!({ "state": "gone", "hiddenMs": 1_200.6 })),
        ];
        let s = summarize(&events, &screens, JUDGING_REVISION);
        assert_eq!((s.hidden_ms, s.visibility), (6_200, 2));
        let back = summarize(&events[..2], &screens, JUDGING_REVISION);
        assert_eq!((back.hidden_ms, back.visibility), (5_000, 1));
        let none = summarize(&[click(1, 0.0, 0.0)], &screens, JUDGING_REVISION);
        assert_eq!((none.hidden_ms, none.visibility), (0, 0));
        let odd = vec![
            vis(1, json!({ "state": "visible", "hiddenMs": -9 })),
            vis(2, json!({ "state": "asleep", "hiddenMs": 7 })),
        ];
        let odd = summarize(&odd, &screens, JUDGING_REVISION);
        assert_eq!(
            (odd.hidden_ms, odd.visibility),
            (0, 1),
            "a negative time and an unknown state are nothing"
        );
    }

    /// A request the page itself cancelled soon after starting it (the recorder
    /// marks it `cancelled`) is not a failed request; one with no answer is.
    #[test]
    fn a_request_the_page_cancelled_is_not_a_failure() {
        let net = |payload: Value| custom("oxy-network", 1, payload);
        let events = vec![
            net(json!({ "method": "PUT", "status": 0, "cancelled": true })),
            net(json!({ "method": "PUT", "status": 0 })),
            net(json!({ "method": "GET", "status": 502 })),
        ];
        let s = summarize(&events, &Screens::new(BASE, &[]), JUDGING_REVISION);
        assert_eq!(s.network_errors, 2);
    }
}
