//! Where clicks landed, how far down people scrolled, and which clicks got no
//! answer: read from a chunk's `oxy-click` / `oxy-scroll` events (the platform
//! recorder's own) for heatmaps, and from what the page did next for dead
//! clicks.
//!
//! Pure, like [`super::summary`].

use serde_json::Value;

use super::screens::Screens;

/// Per chunk. A chunk covers five seconds; past these it is a script clicking.
const MAX_CLICKS: usize = 500;
const MAX_SCROLLS: usize = 100;
const MAX_ELEMENT_LEN: usize = 160;
const MAX_SCROLLER_LEN: usize = 300;

/// One click or tap, as a heatmap draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct ClickPoint {
    pub path: String,
    /// Page coordinates in CSS pixels.
    pub x: i32,
    pub y: i32,
    pub viewport_width: u32,
    pub doc_width: u32,
    pub doc_height: u32,
    pub element: String,
    /// The page's clock, for seeking a recording to the click.
    pub ms: i64,
    /// The scrolling region x/y are inside of (a CSS selector), or empty for
    /// the document.
    pub scroller: String,
}

/// How far down one screen one visit got.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollPoint {
    pub path: String,
    /// Percent of the page's height, 0–100.
    pub depth: u8,
    pub viewport_width: u32,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Points {
    pub clicks: Vec<ClickPoint>,
    pub scrolls: Vec<ScrollPoint>,
    pub dead_clicks: u32,
}

fn num(p: Option<&Value>, key: &str) -> i64 {
    p.and_then(|p| p.get(key))
        .and_then(Value::as_f64)
        .map_or(0, |v| v as i64)
}

fn text<'a>(p: Option<&'a Value>, key: &str) -> &'a str {
    p.and_then(|p| p.get(key))
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn custom<'a>(event: &'a Value, tag: &str) -> Option<Option<&'a Value>> {
    let data = event.get("data")?;
    (event.get("type").and_then(Value::as_u64) == Some(5)
        && data.get("tag").and_then(Value::as_str) == Some(tag))
    .then(|| data.get("payload"))
}

/// The clicks, scroll depths and dead clicks of one chunk.
pub fn points(events: &[Value], screens: &Screens<'_>) -> Points {
    let mut out = Points::default();
    for event in events {
        if let Some(p) = custom(event, "oxy-click") {
            if out.clicks.len() < MAX_CLICKS {
                out.clicks.push(ClickPoint {
                    path: screens.of(text(p, "path")),
                    x: num(p, "x").clamp(0, i32::MAX as i64) as i32,
                    y: num(p, "y").clamp(0, i32::MAX as i64) as i32,
                    viewport_width: num(p, "vw").clamp(0, u32::MAX as i64) as u32,
                    doc_width: num(p, "dw").clamp(0, u32::MAX as i64) as u32,
                    doc_height: num(p, "dh").clamp(0, u32::MAX as i64) as u32,
                    element: text(p, "el").chars().take(MAX_ELEMENT_LEN).collect(),
                    ms: event.get("timestamp").and_then(Value::as_i64).unwrap_or(0),
                    scroller: text(p, "sc").chars().take(MAX_SCROLLER_LEN).collect(),
                });
            }
        } else if let Some(p) = custom(event, "oxy-scroll")
            && out.scrolls.len() < MAX_SCROLLS
        {
            out.scrolls.push(ScrollPoint {
                path: screens.of(text(p, "path")),
                depth: num(p, "depth").clamp(0, 100) as u8,
                viewport_width: num(p, "vw").clamp(0, u32::MAX as i64) as u32,
            });
        }
    }
    out.dead_clicks = dead_clicks_at(events).len() as u32;
    out
}

/// When each dead click happened: the recorder's `oxy-dead-click`, which it
/// sends for a click that nothing answered within a second (no DOM change, no
/// snapshot, no navigation). The recorder judges it because it is the only
/// place that sees the second after a click whole: a chunk ends every five
/// seconds, and a click in a chunk's last second would never be judged here.
/// Clicks on inputs, text areas, selects, options and labels are never dead (focus
/// and a caret are their answer, and rrweb records neither as a change).
pub fn dead_clicks_at(events: &[Value]) -> Vec<i64> {
    events
        .iter()
        .filter(|e| custom(e, "oxy-dead-click").is_some())
        .map(|e| e.get("timestamp").and_then(Value::as_i64).unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BASE: &str = "/customer-apps/acme/ops/";
    const SCREENS: Screens<'static> = Screens::new(BASE, &[]);

    fn click(ts: i64, el: &str) -> Value {
        json!({ "type": 5, "timestamp": ts, "data": { "tag": "oxy-click", "payload": {
            "path": "/customer-apps/acme/ops/checklists", "x": 120.6, "y": 900, "vw": 820,
            "dw": 820, "dh": 2400, "el": el } } })
    }

    fn mutation(ts: i64) -> Value {
        json!({ "type": 3, "timestamp": ts, "data": { "source": 0, "adds": [] } })
    }

    #[test]
    fn a_click_is_kept_where_it_landed() {
        let p = points(
            &[click(10, "button#save"), mutation(20), mutation(3_000)],
            &SCREENS,
        );
        assert_eq!(p.clicks.len(), 1);
        let c = &p.clicks[0];
        assert_eq!(
            (c.path.as_str(), c.x, c.y, c.viewport_width, c.doc_height),
            ("/checklists", 120, 900, 820, 2400)
        );
        assert_eq!(c.element, "button#save");
        assert_eq!(p.dead_clicks, 0, "the page answered");
    }

    #[test]
    fn a_click_inside_a_scrolling_region_keeps_its_region() {
        let ev = json!({ "type": 5, "timestamp": 1, "data": { "tag": "oxy-click", "payload": {
            "path": "/customer-apps/acme/ops/x", "x": 26, "y": 2418, "vw": 800, "dw": 800, "dh": 3010,
            "el": "button#b8", "sc": "body > div.oxy-shell > main.oxy-shell__main" } } });
        let p = points(&[ev], &SCREENS);
        assert_eq!(
            p.clicks[0].scroller,
            "body > div.oxy-shell > main.oxy-shell__main"
        );
        assert_eq!((p.clicks[0].y, p.clicks[0].doc_height), (2418, 3010));
        assert_eq!(
            points(&[click(0, "a")], &SCREENS).clicks[0].scroller,
            "",
            "the document"
        );
    }

    #[test]
    fn dead_clicks_are_the_recorders_own_verdicts() {
        let dead = |ts: i64| json!({ "type": 5, "timestamp": ts, "data": { "tag": "oxy-dead-click", "payload": { "el": "h1" } } });
        let events = [
            click(0, "h1"),
            dead(1_000),
            click(2_000, "button"),
            mutation(2_050),
        ];
        assert_eq!(dead_clicks_at(&events), vec![1_000]);
        assert_eq!(points(&events, &SCREENS).dead_clicks, 1);
    }

    #[test]
    fn scroll_depth_is_bounded() {
        let ev = json!({ "type": 5, "timestamp": 1, "data": { "tag": "oxy-scroll", "payload": {
            "path": "/customer-apps/acme/ops/temp", "depth": 140, "vw": 390 } } });
        let p = points(&[ev], &SCREENS);
        assert_eq!(
            p.scrolls,
            vec![ScrollPoint {
                path: "/temp".into(),
                depth: 100,
                viewport_width: 390
            }]
        );
    }
}
