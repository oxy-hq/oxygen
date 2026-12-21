//! What the model reads: a recording condensed to a timeline of moments, and a
//! window of sessions condensed to one line each.
//!
//! Never the page itself. A recording's DOM is the screen a person saw, and the
//! model needs none of it to say what happened: screens, clicks (by element
//! descriptor, never text), errors, failed requests, rage and dead clicks, with
//! their times. That is also what keeps a long session inside one request.
//!
//! Rage is the recorder's own verdict when it judges it (`oxy-rage`, sent by a
//! recorder that says `oxy-meta {rev: 2}`): one per burst, across chunks, only
//! for presses the page did not answer. An older recording's rage is still
//! read from its clicks. A request the page cancelled (`cancelled`) is not a
//! failure, and not a moment.
//!
//! Pure, so what the model is shown is testable without a model or a store.

use oxy_observability::ReplaySummary;
use serde_json::Value;

use crate::replay::points::dead_clicks_at;
use crate::replay::screens::{Screens, keys_in};

/// Lines of one session's timeline. A two-hour session of steady work is
/// thousands of clicks; the model is shown the first of them, with the rest
/// counted, which is where a session's trouble almost always is anyway.
const MAX_TIMELINE_LINES: usize = 400;
const MAX_TEXT: usize = 160;

/// The recorder revision that judges rage itself (`oxy-meta` `rev`).
const JUDGING_REVISION: u64 = 2;

/// One recording as timed lines: `mm:ss what happened`. `base` and `app_slug`
/// are what a page's URL is stripped of to name its screen
/// (`crate::replay::screens`).
pub fn timeline(events: &[Value], base: &str, app_slug: &str) -> Vec<String> {
    let Some(start) = events
        .iter()
        .filter_map(|e| e.get("timestamp").and_then(Value::as_i64))
        .min()
    else {
        return Vec::new();
    };
    // No build manifest here: a page load's URL is read with the screen
    // parameters the recorder's own paths carry, so it names the same screen.
    let keys = keys_in(recorded_paths(events));
    let screens = Screens::new(base, &keys).with_app_slug(app_slug);
    let (mut lines, clicks) = moments(events, &screens, start);
    let at = |ts: i64| clock(ts - start);
    for burst in rage_moments(events, &clicks) {
        lines.push((
            burst,
            format!("{} rage click (3+ fast clicks in one place)", at(burst)),
        ));
    }
    for ts in dead_clicks_at(events) {
        lines.push((
            ts,
            format!("{} dead click (nothing on the page changed)", at(ts)),
        ));
    }
    lines.sort_by_key(|(ts, _)| *ts);
    capped(lines)
}

/// The screens the recorder's own events (`oxy-nav`, `oxy-click`, …) carry. A
/// request's path is not a screen.
fn recorded_paths(events: &[Value]) -> impl Iterator<Item = &str> {
    events
        .iter()
        .filter(|e| e.get("type").and_then(Value::as_u64) == Some(5))
        .filter(|e| e.pointer("/data/tag").and_then(Value::as_str) != Some("oxy-network"))
        .filter_map(|e| e.pointer("/data/payload/path").and_then(Value::as_str))
}

/// The timed lines events speak for themselves (screens, the recorder's own
/// events), and the clicks a rage burst is looked for in.
fn moments(
    events: &[Value],
    screens: &Screens<'_>,
    start: i64,
) -> (Vec<(i64, String)>, Vec<(i64, f64, f64)>) {
    let at = |ts: i64| clock(ts - start);
    let mut lines: Vec<(i64, String)> = Vec::new();
    let mut clicks: Vec<(i64, f64, f64)> = Vec::new();
    for event in events {
        let ts = event
            .get("timestamp")
            .and_then(Value::as_i64)
            .unwrap_or(start);
        let data = event.get("data");
        match event.get("type").and_then(Value::as_u64) {
            Some(4) => {
                if let Some(href) = data.and_then(|d| d.get("href")).and_then(Value::as_str) {
                    lines.push((ts, format!("{} opened {}", at(ts), screens.of(href))));
                }
            }
            Some(3) if is_click(data) => clicks.push(click_point(ts, data)),
            Some(5) => {
                if let Some(line) = custom_line(data, screens) {
                    lines.push((ts, format!("{} {line}", at(ts))));
                }
            }
            _ => {}
        }
    }
    (lines, clicks)
}

/// When each rage burst began: the recorder's own `oxy-rage` events when it
/// judged them, else the bursts in the recording's clicks.
fn rage_moments(events: &[Value], clicks: &[(i64, f64, f64)]) -> Vec<i64> {
    if !judges_rage(events) {
        return rage_burst_starts(clicks);
    }
    events
        .iter()
        .filter(|e| custom_tag(e) == Some("oxy-rage"))
        .filter_map(|e| e.get("timestamp").and_then(Value::as_i64))
        .collect()
}

/// Whether the recorder judged rage: it said so (`oxy-meta` `rev` 2 or more),
/// or sent an `oxy-rage`.
fn judges_rage(events: &[Value]) -> bool {
    events.iter().any(|e| match custom_tag(e) {
        Some("oxy-rage") => true,
        Some("oxy-meta") => e
            .pointer("/data/payload/rev")
            .and_then(Value::as_u64)
            .is_some_and(|rev| rev >= JUDGING_REVISION),
        _ => false,
    })
}

fn custom_tag(event: &Value) -> Option<&str> {
    (event.get("type").and_then(Value::as_u64) == Some(5))
        .then(|| event.pointer("/data/tag").and_then(Value::as_str))
        .flatten()
}

fn click_point(ts: i64, data: Option<&Value>) -> (i64, f64, f64) {
    let coord = |k: &str| {
        data.and_then(|d| d.get(k))
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    (ts, coord("x"), coord("y"))
}

/// The first [`MAX_TIMELINE_LINES`] lines, the rest counted.
fn capped(lines: Vec<(i64, String)>) -> Vec<String> {
    let total = lines.len();
    let mut out: Vec<String> = lines
        .into_iter()
        .take(MAX_TIMELINE_LINES)
        .map(|(_, l)| l)
        .collect();
    if total > MAX_TIMELINE_LINES {
        out.push(format!(
            "… {} more moments not shown",
            total - MAX_TIMELINE_LINES
        ));
    }
    out
}

fn is_click(data: Option<&Value>) -> bool {
    data.is_some_and(|d| {
        d.get("source").and_then(Value::as_u64) == Some(2)
            && d.get("type").and_then(Value::as_u64) == Some(2)
    })
}

fn custom_line(data: Option<&Value>, screens: &Screens<'_>) -> Option<String> {
    let d = data?;
    let p = d.get("payload");
    let s = |k: &str| {
        p.and_then(|p| p.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    let n = |k: &str| {
        p.and_then(|p| p.get(k))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    match d.get("tag").and_then(Value::as_str)? {
        "oxy-nav" => Some(format!("went to {}", screens.of(s("path")))),
        "oxy-error" => Some(format!("error {}: {}", clip(s("name")), clip(s("message")))),
        "oxy-network" => {
            let status = n("status");
            let cancelled = p.and_then(|p| p.get("cancelled")) == Some(&Value::Bool(true));
            (!cancelled && (status == 0 || status >= 400)).then(|| {
                format!(
                    "request {} {} failed ({}) after {} ms",
                    s("method"),
                    clip(s("path")),
                    status,
                    n("ms")
                )
            })
        }
        "oxy-click" => Some(format!(
            "clicked {} on {}",
            clip(s("el")),
            screens.of(s("path"))
        )),
        _ => None,
    }
}

/// Text from the page, bounded, with `<` and `>` swapped for `‹` and `›` so
/// nothing in it can open or close the block it is shown to the model in. A
/// swap, not a deletion: an element descriptor (`nav#nav>a`) keeps its shape.
pub fn clip(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '<' => '‹',
            '>' => '›',
            other => other,
        })
        .take(MAX_TEXT)
        .collect()
}

fn rage_burst_starts(clicks: &[(i64, f64, f64)]) -> Vec<i64> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i < clicks.len() {
        let mut j = i;
        while j + 1 < clicks.len() && is_close(clicks[j], clicks[j + 1]) {
            j += 1;
        }
        if j - i + 1 >= 3 {
            starts.push(clicks[i].0);
        }
        i = j + 1;
    }
    starts
}

fn is_close(a: (i64, f64, f64), b: (i64, f64, f64)) -> bool {
    (b.0 - a.0).abs() <= 1_000 && ((b.1 - a.1).powi(2) + (b.2 - a.2).powi(2)).sqrt() <= 32.0
}

/// `ms` as `m:ss` (or `h:mm:ss` past an hour).
pub fn clock(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// One session as one line of a digest's material.
pub fn session_line(s: &ReplaySummary) -> String {
    let screens: Vec<String> = s.paths.iter().take(8).map(|p| clip(p)).collect();
    format!(
        "{} | {} | {} | screens {} | clicks {} | rage {} | dead {} | errors {} | failed requests {}",
        s.recording_id,
        length(s),
        device(s.viewport_width),
        if screens.is_empty() {
            "-".to_string()
        } else {
            screens.join(" > ")
        },
        s.clicks,
        s.rage_clicks,
        s.dead_clicks,
        s.errors,
        s.network_errors,
    )
}

/// How long a session was: the time the app was on screen, as the session
/// list counts it, and the whole span beside it when a hidden tab took some.
fn length(s: &ReplaySummary) -> String {
    let clock = |ms: u64| clock(ms as i64);
    if s.hidden_ms == 0 {
        clock(s.duration_ms)
    } else {
        format!(
            "{} on screen of {}",
            clock(s.active_ms()),
            clock(s.duration_ms)
        )
    }
}

fn device(width: u32) -> &'static str {
    match width {
        0 => "unknown device",
        w if w < 600 => "phone",
        w if w < 1200 => "tablet",
        _ => "desk",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BASE: &str = "/customer-apps/acme/ops/";

    #[test]
    fn a_session_reads_as_timed_moments() {
        let events = vec![
            json!({ "type": 4, "timestamp": 1_000, "data": { "href": "https://h/customer-apps/acme/ops/checklists?x=1" } }),
            json!({ "type": 5, "timestamp": 5_000, "data": { "tag": "oxy-click", "payload": { "el": "button#pass-all", "path": "/customer-apps/acme/ops/checklists" } } }),
            // The page answered the click, so it is not a dead click.
            json!({ "type": 3, "timestamp": 5_100, "data": { "source": 0, "adds": [] } }),
            json!({ "type": 5, "timestamp": 6_000, "data": { "tag": "oxy-error", "payload": { "name": "TypeError", "message": "x is <undefined>" } } }),
            json!({ "type": 5, "timestamp": 7_000, "data": { "tag": "oxy-network", "payload": { "method": "POST", "path": "/fn/photos", "status": 500, "ms": 820 } } }),
            json!({ "type": 5, "timestamp": 8_000, "data": { "tag": "oxy-network", "payload": { "method": "GET", "path": "/ok", "status": 200, "ms": 20 } } }),
        ];
        let lines = timeline(&events, BASE, "ops");
        assert_eq!(lines[0], "0:00 opened /checklists");
        assert_eq!(lines[1], "0:04 clicked button#pass-all on /checklists");
        assert_eq!(
            lines[2], "0:05 error TypeError: x is ‹undefined›",
            "angle brackets are swapped"
        );
        assert_eq!(
            lines[3],
            "0:06 request POST /fn/photos failed (500) after 820 ms"
        );
        assert_eq!(lines.len(), 4, "a request that succeeded is not a moment");
    }

    #[test]
    fn a_page_load_reads_with_the_screen_parameters_the_recorder_used() {
        let events = vec![
            json!({ "type": 4, "timestamp": 1_000, "data": { "href": "https://h/customer-apps/acme/ops/?id=3&module=tasks" } }),
            json!({ "type": 5, "timestamp": 2_000, "data": { "tag": "oxy-nav", "payload": { "path": "/?module=reports" } } }),
            json!({ "type": 5, "timestamp": 3_000, "data": { "tag": "oxy-network", "payload": { "method": "GET", "path": "/fn/x?page=2", "status": 500, "ms": 5 } } }),
        ];
        let lines = timeline(&events, BASE, "ops");
        assert_eq!(lines[0], "0:00 opened /?module=tasks");
        assert_eq!(lines[1], "0:01 went to /?module=reports");
    }

    #[test]
    fn a_click_nothing_answered_reads_as_a_dead_click() {
        let events = vec![
            json!({ "type": 5, "timestamp": 0, "data": { "tag": "oxy-click", "payload": { "el": "button#save", "path": "/customer-apps/acme/ops/x" } } }),
            json!({ "type": 5, "timestamp": 1_000, "data": { "tag": "oxy-dead-click", "payload": { "el": "button#save", "path": "/customer-apps/acme/ops/x" } } }),
        ];
        let lines = timeline(&events, BASE, "ops");
        assert!(
            lines.contains(&"0:01 dead click (nothing on the page changed)".to_string()),
            "{lines:?}"
        );
    }

    #[test]
    fn a_rage_burst_is_one_moment() {
        let click = |ts: i64| json!({ "type": 3, "timestamp": ts, "data": { "source": 2, "type": 2, "x": 10.0, "y": 10.0 } });
        let mutation =
            |ts: i64| json!({ "type": 3, "timestamp": ts, "data": { "source": 0, "adds": [] } });
        let events = vec![
            click(0),
            mutation(50),
            click(200),
            mutation(250),
            click(400),
            mutation(450),
            click(600),
            mutation(650),
        ];
        let lines = timeline(&events, BASE, "ops");
        assert_eq!(
            lines.iter().filter(|l| l.contains("rage click")).count(),
            1,
            "{lines:?}"
        );
    }

    #[test]
    fn clicks_apart_in_time_or_place_are_not_a_rage_burst() {
        let click = |ts: i64, x: f64| json!({ "type": 3, "timestamp": ts, "data": { "source": 2, "type": 2, "x": x, "y": 10.0 } });
        // One spot, two seconds apart: a person working through a list.
        let slow = vec![
            click(0, 10.0),
            click(2_000, 10.0),
            click(4_000, 10.0),
            click(6_000, 10.0),
        ];
        // Fast, each 200 px from the last: four different buttons.
        let spread = vec![
            click(0, 10.0),
            click(200, 210.0),
            click(400, 410.0),
            click(600, 610.0),
        ];
        for events in [slow, spread] {
            let lines = timeline(&events, BASE, "ops");
            assert!(!lines.iter().any(|l| l.contains("rage click")), "{lines:?}");
        }
    }

    #[test]
    fn only_a_mouse_click_counts_toward_a_rage_burst() {
        let click = |ts: i64| json!({ "type": 3, "timestamp": ts, "data": { "source": 2, "type": 2, "x": 10.0, "y": 10.0 } });
        // A mouse-up (source 2, type 0) and a page mutation (source 0), on the
        // same spot within the same second: two clicks with these between them
        // are still two, not a burst of four.
        let mouse_up = json!({ "type": 3, "timestamp": 50, "data": { "source": 2, "type": 0, "x": 10.0, "y": 10.0 } });
        let mutation = json!({ "type": 3, "timestamp": 60, "data": { "source": 0, "adds": [] } });
        let events = vec![click(0), mouse_up, mutation, click(200)];
        let lines = timeline(&events, BASE, "ops");
        assert!(!lines.iter().any(|l| l.contains("rage click")), "{lines:?}");
    }

    /// A recorder that judges rage says so; its clicks are then never read for
    /// a burst (three answered presses are not rage), and each `oxy-rage` is.
    #[test]
    fn a_judging_recorders_rage_is_its_own() {
        let click = |ts: i64| json!({ "type": 3, "timestamp": ts, "data": { "source": 2, "type": 2, "x": 10.0, "y": 10.0 } });
        let custom = |ts: i64, tag: &str, payload: Value| json!({ "type": 5, "timestamp": ts, "data": { "tag": tag, "payload": payload } });
        let rage_lines = |events: &[Value]| -> Vec<String> {
            timeline(events, BASE, "ops")
                .into_iter()
                .filter(|l| l.contains("rage click"))
                .collect()
        };
        let mut events = vec![
            custom(0, "oxy-meta", json!({ "rev": 2 })),
            click(100),
            click(300),
            click(500),
        ];
        assert!(rage_lines(&events).is_empty(), "the recorder judged none");
        assert_eq!(
            rage_lines(&events[1..]).len(),
            1,
            "an older recording's clicks still read"
        );
        events.push(custom(
            5_000,
            "oxy-rage",
            json!({ "x": 10, "y": 10, "n": 3 }),
        ));
        assert_eq!(
            rage_lines(&events),
            ["0:05 rage click (3+ fast clicks in one place)"]
        );
    }

    #[test]
    fn a_request_the_page_cancelled_is_not_a_failure() {
        let net = |ts: i64, payload: Value| json!({ "type": 5, "timestamp": ts, "data": { "tag": "oxy-network", "payload": payload } });
        let events = vec![
            net(
                0,
                json!({ "method": "PUT", "path": "/fn/photo", "status": 0, "ms": 200, "cancelled": true }),
            ),
            net(
                1_000,
                json!({ "method": "PUT", "path": "/fn/photo", "status": 0, "ms": 30_000 }),
            ),
        ];
        assert_eq!(
            timeline(&events, BASE, "ops"),
            ["0:01 request PUT /fn/photo failed (0) after 30000 ms"]
        );
    }

    /// On an org subdomain a page opens at `/a/<slug>/...`: the same screen.
    #[test]
    fn a_page_on_the_org_subdomain_reads_as_its_screen() {
        let events = vec![
            json!({ "type": 4, "timestamp": 0, "data": { "href": "https://acme.oxy.tech/a/ops/checklists" } }),
        ];
        assert_eq!(timeline(&events, BASE, "ops"), ["0:00 opened /checklists"]);
    }

    #[test]
    fn clocks_read_like_a_player() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(65_000), "1:05");
        assert_eq!(clock(3_725_000), "1:02:05");
    }

    #[test]
    fn a_session_line_carries_its_id_and_its_trouble() {
        let s = ReplaySummary {
            recording_id: "r1".into(),
            duration_ms: 125_000,
            viewport_width: 800,
            paths: vec!["/a".into(), "/b<script>".into()],
            rage_clicks: 2,
            errors: 1,
            ..Default::default()
        };
        let line = session_line(&s);
        assert!(
            line.starts_with("r1 | 2:05 | tablet | screens /a > /b‹script› |"),
            "{line}"
        );
        assert!(line.contains("rage 2 | dead 0 | errors 1"));
    }

    /// A phone left on the counter: the model reads the time the app was on
    /// screen, as the session list shows it, not the span with the hidden time.
    #[test]
    fn a_session_line_says_how_long_the_app_was_on_screen() {
        let s = ReplaySummary {
            recording_id: "r1".into(),
            duration_ms: 53 * 60_000,
            hidden_ms: 27 * 60_000,
            viewport_width: 390,
            ..Default::default()
        };
        let line = session_line(&s);
        assert!(
            line.starts_with("r1 | 26:00 on screen of 53:00 | phone |"),
            "{line}"
        );
    }
}
