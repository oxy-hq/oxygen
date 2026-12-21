//! `POST <app-base>/__oxy/replay` — one chunk of a session recording.
//!
//! Dispatched from inside the app's own gate, like `__oxy/beacon`
//! (`crate::serve`), so it inherits exactly the viewers who can open the app
//! and makes no second authorization decision. The same caveat applies: the
//! app's own JavaScript can post here too. A row means "a page of this app sent
//! the recorder's shape", never "the platform's recorder must have".
//!
//! ## Wire format
//!
//! ```json
//! { "v": 1, "rid": "<uuid>", "seq": 0, "b": "<build id>", "r": 2, "events": [ … rrweb events … ] }
//! ```
//!
//! optionally gzipped (`Content-Encoding: gzip`). `rid` names one page load;
//! `seq` orders its chunks. `r` is the recorder's revision (absent is 1): from
//! [`JUDGING_REVISION`](super::summary::JUDGING_REVISION) on, the recorder
//! judges rage and names its own clicks ([`super::summary`]). A gzipped body is stored exactly as received, so the
//! server pays for one inflate (to validate and count) and no deflate.
//!
//! A body that fails to parse only for a lone UTF-16 surrogate escape (a string
//! an older recorder cut in the middle of a character) is repaired once, each
//! lone half replaced by U+FFFD, and the repaired JSON is what is stored: a 400
//! would stop that recorder for good, and lose the whole recording when the
//! string was in its first chunk.
//!
//! ## Order of the write
//!
//! The chunk's bytes are stored first (awaited), then its index row is queued
//! (never awaited, like every custom-app telemetry row). A row lost to a
//! ClickHouse outage leaves an unlisted chunk that expires with its day; the
//! other order would list a chunk that does not exist.

use std::io::Read;
use std::time::Duration;

use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use oxy_surface_core::rate_limit::Deferred;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::screens::Screens;
use super::summary::summarize;
use oxy_custom_apps::storage::replays;

/// Largest body accepted as sent (gzipped or not). The recorder flushes every
/// few seconds, so a chunk this size means a page doing something unusual;
/// the recorder splits a large first snapshot rather than sending one body.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Largest body after inflating. Bounds what a small gzip bomb can make the
/// server allocate.
const MAX_INFLATED_BYTES: u64 = 8 * 1024 * 1024;
/// Events per chunk.
const MAX_EVENTS: usize = 5_000;
/// Chunks per recording: two hours at the recorder's five-second flush. A page
/// left open past that stops recording; the recorder stops itself there too.
pub const MAX_SEQ: u32 = 1_440;
/// Chunks per `(viewer, app)` per minute. One tab sends twelve; this allows
/// several tabs and a burst on unload.
const RATE_PER_MIN: u64 = 120;
const RATE_WINDOW: Duration = Duration::from_secs(60);
/// `EventType` values rrweb 2.2 defines: 0–8, `Asset` (7) and `Annotation`
/// (8) included.
const MAX_EVENT_TYPE: u64 = 8;
const WIRE_VERSION: u32 = 1;

static LIMITER: Deferred = Deferred::new(&oxy_platform::ProcessPlatformDb);

/// Who sent a chunk, and into which app and environment: resolved by the serve
/// path behind the app's gate and handed over whole.
pub struct ReplayOrigin {
    pub app_id: Uuid,
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub user_email: String,
    pub environment: String,
    /// The build the serve path resolved; the page's own `b` wins when valid,
    /// since a long-open tab may be on an older build.
    pub build_id: String,
    pub base_path: String,
    /// The app's slug: on an org subdomain the page is served under
    /// `/a/<slug>/`, which a screen is stripped of too ([`Screens::with_app_slug`]).
    pub app_slug: String,
    /// The serving build's `insights.screenParams`: the query parameters that
    /// are part of a screen ([`super::screens`]).
    pub screen_params: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Chunk {
    #[serde(default)]
    v: u32,
    rid: Uuid,
    seq: u32,
    #[serde(default)]
    b: Option<String>,
    /// The recorder's revision; absent is 1.
    #[serde(default = "first_revision")]
    r: u32,
    #[serde(default)]
    events: Vec<Value>,
}

fn first_revision() -> u32 {
    1
}

/// A chunk that passed every check, with the bytes to store.
#[derive(Debug)]
pub(super) struct Admitted {
    pub rid: Uuid,
    pub seq: u32,
    pub build: Option<String>,
    /// The recorder's revision (`r`), 1 when absent.
    pub revision: u32,
    pub events: Vec<Value>,
    /// What goes to storage: the body as received when it came gzipped,
    /// otherwise the JSON gzipped here.
    pub stored: Vec<u8>,
}

/// The decision half, testable without a store: inflate, parse and bound one
/// body. Any failure is the status to answer with.
pub(super) fn admit(headers: &HeaderMap, body: &[u8]) -> Result<Admitted, StatusCode> {
    if body.len() > MAX_BODY_BYTES {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let gzipped = headers
        .get(header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("gzip"));
    let json = if gzipped {
        inflate(body)?
    } else {
        body.to_vec()
    };
    let (chunk, repaired) = parse_chunk(&json)?;
    if chunk.v != WIRE_VERSION || chunk.seq > MAX_SEQ {
        return Err(StatusCode::BAD_REQUEST);
    }
    if chunk.events.is_empty() || chunk.events.len() > MAX_EVENTS {
        return Err(StatusCode::BAD_REQUEST);
    }
    if !chunk.events.iter().all(is_event) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let stored = match repaired {
        Some(fixed) => deflate(&fixed)?,
        None if gzipped => body.to_vec(),
        None => deflate(&json)?,
    };
    Ok(Admitted {
        rid: chunk.rid,
        seq: chunk.seq,
        build: chunk.b.filter(|b| is_build_id(b)),
        revision: chunk.r,
        events: chunk.events,
        stored,
    })
}

/// Parse one chunk. One that fails only for a lone surrogate is repaired once
/// ([`repair_lone_surrogates`]) and parsed again; the repaired JSON comes back
/// with it, to be stored in place of what was sent.
fn parse_chunk(json: &[u8]) -> Result<(Chunk, Option<Vec<u8>>), StatusCode> {
    if let Ok(chunk) = serde_json::from_slice::<Chunk>(json) {
        return Ok((chunk, None));
    }
    let fixed = repair_lone_surrogates(json).ok_or(StatusCode::BAD_REQUEST)?;
    let chunk = serde_json::from_slice(&fixed).map_err(|_| StatusCode::BAD_REQUEST)?;
    Ok((chunk, Some(fixed)))
}

/// `json` with every lone UTF-16 surrogate escape (a `\uD800`-`\uDFFF` that is
/// not one half of a high-low pair) replaced by `\uFFFD`, or `None` when it
/// held none. Escape-aware: an escaped backslash followed by `uD800` is text,
/// and is left as it is.
fn repair_lone_surrogates(json: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(json.len());
    let (mut i, mut changed) = (0, false);
    while i < json.len() {
        if json[i] != b'\\' {
            out.push(json[i]);
            i += 1;
            continue;
        }
        let escape = escape_at(json, i);
        match escape {
            Escape::Keep(len) => out.extend_from_slice(&json[i..i + len]),
            Escape::Lone => {
                out.extend_from_slice(b"\\uFFFD");
                changed = true;
            }
        }
        i += escape.len();
    }
    changed.then_some(out)
}

/// The escape a backslash at `json[i]` starts.
enum Escape {
    /// Kept as written, this many bytes long.
    Keep(usize),
    /// A lone surrogate half (`\uXXXX`, six bytes).
    Lone,
}

impl Escape {
    fn len(&self) -> usize {
        match self {
            Escape::Keep(len) => *len,
            Escape::Lone => 6,
        }
    }
}

fn escape_at(json: &[u8], i: usize) -> Escape {
    const HIGH: std::ops::RangeInclusive<u16> = 0xD800..=0xDBFF;
    const LOW: std::ops::RangeInclusive<u16> = 0xDC00..=0xDFFF;
    match unit_at(json, i) {
        Some(high) if HIGH.contains(&high) => match unit_at(json, i + 6) {
            Some(low) if LOW.contains(&low) => Escape::Keep(12),
            _ => Escape::Lone,
        },
        Some(low) if LOW.contains(&low) => Escape::Lone,
        Some(_) => Escape::Keep(6),
        // `\\`, `\"`, `\n`…: the backslash and the character it escapes.
        None => Escape::Keep(2.min(json.len() - i)),
    }
}

/// The UTF-16 unit a `\uXXXX` escape at `json[i..]` spells, if one is there.
fn unit_at(json: &[u8], i: usize) -> Option<u16> {
    let escape = json.get(i..i + 6)?;
    let hex = &escape[2..];
    if escape[..2] != *b"\\u" || !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
}

/// An rrweb event: an object with a known numeric type and a timestamp.
fn is_event(event: &Value) -> bool {
    event.is_object()
        && event
            .get("type")
            .and_then(Value::as_u64)
            .is_some_and(|t| t <= MAX_EVENT_TYPE)
        && event.get("timestamp").and_then(Value::as_i64).is_some()
}

fn is_build_id(b: &str) -> bool {
    !b.is_empty() && b.len() <= 64 && b.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn inflate(body: &[u8]) -> Result<Vec<u8>, StatusCode> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(body)
        .take(MAX_INFLATED_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    if out.len() as u64 > MAX_INFLATED_BYTES {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    Ok(out)
}

fn deflate(json: &[u8]) -> Result<Vec<u8>, StatusCode> {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder
        .write_all(json)
        .and_then(|()| encoder.finish())
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// Inflate one stored chunk and take its events. The reader's half of the
/// format, kept beside the writer's so the two cannot drift.
pub(super) fn events_of_stored(stored: &[u8]) -> Option<Vec<Value>> {
    let json = inflate(stored).ok()?;
    serde_json::from_slice::<Chunk>(&json)
        .ok()
        .map(|c| c.events)
}

/// Handle one chunk. `204` when stored, or when there is nowhere to index it:
/// with observability capture off a stored chunk could never be listed, so it
/// is not stored at all.
pub async fn handle(
    origin: ReplayOrigin,
    headers: &HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !oxy_observability::custom_app_sink::is_enabled() {
        return StatusCode::NO_CONTENT.into_response();
    }
    // The limit first: a refused chunk then costs reading its body and no
    // more, not an 8 MiB inflate and parse.
    if LIMITER.over(
        format!("replay:{}:{}", origin.user_id, origin.app_id),
        RATE_PER_MIN,
        RATE_WINDOW,
    ) {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let mut chunk = match admit(headers, &body) {
        Ok(c) => c,
        Err(status) => return status.into_response(),
    };
    let now = chrono::Utc::now();
    let key = replays::chunk_key(
        now.date_naive(),
        origin.app_id,
        &origin.environment,
        chunk.rid,
        chunk.seq,
    );
    let bytes = chunk.stored.len();
    if let Err(e) = replays::put_chunk(&key, std::mem::take(&mut chunk.stored)).await {
        tracing::warn!(app_id = %origin.app_id, "session replay chunk not stored: {e}");
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let stored = Stored {
        key,
        bytes,
        at_ms: now.timestamp_millis(),
    };
    oxy_observability::record_custom_app_replay_chunks(vec![index_row(
        origin, chunk, stored, headers,
    )]);
    StatusCode::NO_CONTENT.into_response()
}

/// Where a chunk's bytes went: its key, stored size and the server's clock.
struct Stored {
    key: String,
    bytes: usize,
    at_ms: i64,
}

/// The index row of one stored chunk: who and where from the serve path, what
/// it held from its events, and the request's address and browser.
fn index_row(
    origin: ReplayOrigin,
    chunk: Admitted,
    stored: Stored,
    headers: &HeaderMap,
) -> oxy_observability::CustomAppReplayChunkRecord {
    let screens =
        Screens::new(&origin.base_path, &origin.screen_params).with_app_slug(&origin.app_slug);
    let summary = summarize(&chunk.events, &screens, chunk.revision);
    let marks = super::marks::marks(&chunk.events, &screens);
    let session_id = oxy_custom_apps::tracking::session_id_from_headers(headers)
        .map(|s| s.to_string())
        .unwrap_or_default();
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .chars()
        .take(256)
        .collect();
    oxy_observability::CustomAppReplayChunkRecord {
        timestamp_ms: stored.at_ms,
        org_id: origin.org_id.to_string(),
        app_id: origin.app_id.to_string(),
        environment: origin.environment,
        build_id: chunk.build.unwrap_or(origin.build_id),
        recording_id: chunk.rid.to_string(),
        session_id,
        user_id: origin.user_id.to_string(),
        user_email: origin.user_email,
        seq: chunk.seq,
        object_key: stored.key,
        bytes: stored.bytes.min(u32::MAX as usize) as u32,
        events: summary.events,
        first_event_ms: summary.first_ms,
        last_event_ms: summary.last_ms,
        clicks: summary.clicks,
        rage_clicks: summary.rage_clicks,
        errors: summary.errors,
        network_errors: summary.network_errors,
        navigations: summary.navigations,
        dead_clicks: summary.dead_clicks,
        paths: summary.paths,
        user_agent,
        viewport_width: summary.viewport_width,
        clicks_at: summary.points.clicks.into_iter().map(click_of).collect(),
        scrolls: summary.points.scrolls.into_iter().map(scroll_of).collect(),
        ip: oxy_shared::forwarded::client_ip(headers).unwrap_or_default(),
        tags: marks.tags,
        fields: marks.fields,
        submits: marks.submits,
        hidden_ms: summary.hidden_ms,
        visibility: summary.visibility,
    }
}

fn click_of(c: super::points::ClickPoint) -> oxy_observability::ReplayClick {
    oxy_observability::ReplayClick {
        path: c.path,
        x: c.x,
        y: c.y,
        viewport_width: c.viewport_width,
        doc_width: c.doc_width,
        doc_height: c.doc_height,
        element: c.element,
        ms: c.ms,
        scroller: c.scroller,
    }
}

fn scroll_of(s: super::points::ScrollPoint) -> oxy_observability::ReplayScroll {
    oxy_observability::ReplayScroll {
        path: s.path,
        depth: s.depth,
        viewport_width: s.viewport_width,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn body(v: Value) -> Vec<u8> {
        serde_json::to_vec(&v).unwrap()
    }

    fn chunk(events: Value) -> Value {
        json!({ "v": 1, "rid": Uuid::nil(), "seq": 0, "b": "build-1", "events": events })
    }

    fn gzip_headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::CONTENT_ENCODING, "gzip".parse().unwrap());
        h
    }

    #[test]
    fn a_plain_chunk_is_admitted_and_stored_gzipped() {
        let raw = body(chunk(json!([{ "type": 2, "timestamp": 1, "data": {} }])));
        let admitted = admit(&HeaderMap::new(), &raw).expect("admitted");
        assert_eq!(admitted.events.len(), 1);
        assert_eq!(admitted.build.as_deref(), Some("build-1"));
        assert_eq!(&admitted.stored[..2], &[0x1f, 0x8b], "stored as gzip");
        assert_eq!(events_of_stored(&admitted.stored).unwrap().len(), 1);
    }

    #[test]
    fn a_gzipped_chunk_is_stored_exactly_as_sent() {
        let raw = deflate(&body(chunk(
            json!([{ "type": 4, "timestamp": 1, "data": {} }]),
        )))
        .unwrap();
        let admitted = admit(&gzip_headers(), &raw).expect("admitted");
        assert_eq!(admitted.stored, raw);
    }

    #[test]
    fn malformed_or_oversized_chunks_are_refused() {
        let h = HeaderMap::new();
        assert_eq!(admit(&h, b"not json").unwrap_err(), StatusCode::BAD_REQUEST);
        assert_eq!(
            admit(&h, &body(chunk(json!([])))).unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        let bad_type = chunk(json!([{ "type": 9, "timestamp": 1 }]));
        assert_eq!(
            admit(&h, &body(bad_type)).unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        let no_ts = chunk(json!([{ "type": 2 }]));
        assert_eq!(
            admit(&h, &body(no_ts)).unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        let mut late = chunk(json!([{ "type": 2, "timestamp": 1 }]));
        late["seq"] = json!(MAX_SEQ + 1);
        assert_eq!(admit(&h, &body(late)).unwrap_err(), StatusCode::BAD_REQUEST);
        let mut v2 = chunk(json!([{ "type": 2, "timestamp": 1 }]));
        v2["v"] = json!(2);
        assert_eq!(admit(&h, &body(v2)).unwrap_err(), StatusCode::BAD_REQUEST);
        let big = vec![b' '; MAX_BODY_BYTES + 1];
        assert_eq!(admit(&h, &big).unwrap_err(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[test]
    fn a_gzip_bomb_is_refused_after_the_inflate_limit() {
        let pad = " ".repeat(MAX_INFLATED_BYTES as usize + 10);
        let bomb = deflate(format!("{{\"v\":1{pad}}}").as_bytes()).unwrap();
        assert!(bomb.len() < MAX_BODY_BYTES, "the bomb is small on the wire");
        assert_eq!(
            admit(&gzip_headers(), &bomb).unwrap_err(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }

    #[test]
    fn a_build_id_from_the_page_must_look_like_one() {
        let mut c = chunk(json!([{ "type": 2, "timestamp": 1 }]));
        c["b"] = json!("../../etc");
        assert_eq!(admit(&HeaderMap::new(), &body(c)).unwrap().build, None);
    }

    /// The index row carries where the page connected from (the entry the load
    /// balancer wrote: the last one), what the app tagged, and its form use.
    #[test]
    fn an_index_row_carries_the_address_the_tags_and_the_form_use() {
        let events = json!([
            { "type": 4, "timestamp": 1, "data": { "href": "https://x/temps", "width": 800, "height": 600 } },
            { "type": 5, "timestamp": 2, "data": { "tag": "oxy-tags", "payload": { "tags": { "store": "7" } } } },
            { "type": 5, "timestamp": 3, "data": { "tag": "oxy-field", "payload": { "path": "/temps", "form": "log", "field": "temp", "ms": 900, "filled": true } } },
            { "type": 5, "timestamp": 4, "data": { "tag": "oxy-form", "payload": { "path": "/temps", "form": "log" } } }
        ]);
        let chunk = admit(&HeaderMap::new(), &body(chunk(events))).expect("admitted");
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "6.6.6.6, 203.0.113.9".parse().unwrap());
        let origin = ReplayOrigin {
            app_id: Uuid::nil(),
            org_id: Uuid::nil(),
            user_id: Uuid::nil(),
            user_email: "a@b.c".into(),
            environment: "production".into(),
            build_id: "served".into(),
            base_path: "/".into(),
            app_slug: String::new(),
            screen_params: Vec::new(),
        };
        let stored = Stored {
            key: "k".into(),
            bytes: 10,
            at_ms: 5,
        };
        let row = index_row(origin, chunk, stored, &headers);
        assert_eq!(row.ip, "203.0.113.9");
        assert_eq!(row.tags, vec!["store=7".to_string()]);
        assert_eq!(row.fields.len(), 1);
        assert_eq!(row.fields[0].field, "temp");
        assert_eq!(row.submits.len(), 1);
        assert_eq!(row.build_id, "build-1", "the page's own build wins");
        assert_eq!(row.viewport_width, 800);
    }

    fn origin() -> ReplayOrigin {
        ReplayOrigin {
            app_id: Uuid::nil(),
            org_id: Uuid::nil(),
            user_id: Uuid::nil(),
            user_email: String::new(),
            environment: "production".into(),
            build_id: "served".into(),
            base_path: "/customer-apps/acme/store-ops/".into(),
            app_slug: "store-ops".into(),
            screen_params: Vec::new(),
        }
    }

    fn stored() -> Stored {
        Stored {
            key: "k".into(),
            bytes: 10,
            at_ms: 5,
        }
    }

    /// A judging recorder's chunk (`r: 2`) is counted from its own events, and
    /// its hidden time and last visibility reach the index row. On an org
    /// subdomain the screen is stripped of `/a/<slug>/`.
    #[test]
    fn a_judging_chunk_carries_its_rage_its_hidden_time_and_its_screen() {
        let events = json!([
            { "type": 4, "timestamp": 1, "data": { "href": "https://acme.oxy.tech/a/store-ops/temps", "width": 390, "height": 800 } },
            { "type": 5, "timestamp": 2, "data": { "tag": "oxy-click", "payload": { "x": 1, "y": 1 } } },
            { "type": 5, "timestamp": 3, "data": { "tag": "oxy-rage", "payload": { "x": 1, "y": 1, "n": 3 } } },
            { "type": 5, "timestamp": 4, "data": { "tag": "oxy-visibility", "payload": { "state": "visible", "hiddenMs": 4000 } } },
            { "type": 5, "timestamp": 5, "data": { "tag": "oxy-visibility", "payload": { "state": "hidden" } } }
        ]);
        let mut c = chunk(events);
        c["r"] = json!(2);
        let admitted = admit(&HeaderMap::new(), &body(c)).expect("admitted");
        assert_eq!(admitted.revision, 2);
        let row = index_row(origin(), admitted, stored(), &HeaderMap::new());
        assert_eq!((row.clicks, row.rage_clicks), (1, 1));
        assert_eq!(row.hidden_ms, 4_000);
        assert_eq!(row.visibility, oxy_observability::replay_visibility::HIDDEN);
        assert_eq!(row.paths, vec!["/temps".to_string()]);
    }

    #[test]
    fn a_chunk_without_a_revision_is_the_first() {
        let raw = body(chunk(json!([{ "type": 2, "timestamp": 1 }])));
        assert_eq!(admit(&HeaderMap::new(), &raw).unwrap().revision, 1);
    }

    /// What `JSON.stringify` writes for a string cut between the halves of an
    /// emoji: a lone surrogate escape, which `serde_json` refuses.
    fn with_tag(value: &str) -> Vec<u8> {
        format!(
            r#"{{"v":1,"rid":"{}","seq":0,"events":[{{"type":5,"timestamp":1,"data":{{"tag":"oxy-tags","payload":{{"tags":{{"note":"{value}"}}}}}}}}]}}"#,
            Uuid::nil()
        )
        .into_bytes()
    }

    fn tag_of(admitted: &Admitted) -> String {
        let events = events_of_stored(&admitted.stored).expect("the stored chunk reads back");
        events[0]["data"]["payload"]["tags"]["note"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn a_lone_high_surrogate_is_repaired_and_stored_repaired() {
        let raw = with_tag(r"cake \ud83c");
        assert!(
            serde_json::from_slice::<Value>(&raw).is_err(),
            "serde refuses it"
        );
        let admitted = admit(&HeaderMap::new(), &raw).expect("admitted after repair");
        assert_eq!(tag_of(&admitted), "cake \u{fffd}");
        let before_text = with_tag(r"\ud83cx");
        assert_eq!(
            tag_of(&admit(&HeaderMap::new(), &before_text).unwrap()),
            "\u{fffd}x"
        );
    }

    #[test]
    fn a_lone_low_surrogate_is_repaired_and_a_whole_pair_is_kept() {
        let low = admit(&HeaderMap::new(), &with_tag(r"\udf70 left")).expect("admitted");
        assert_eq!(tag_of(&low), "\u{fffd} left");
        let pair = admit(&HeaderMap::new(), &with_tag(r"\ud83c\udf70")).expect("admitted");
        assert_eq!(tag_of(&pair), "\u{1f370}");
        let gz = deflate(&with_tag(r"ok")).unwrap();
        assert_eq!(
            admit(&gzip_headers(), &gz).unwrap().stored,
            gz,
            "a body with nothing to repair is stored as sent"
        );
    }

    /// An escaped backslash followed by `ud83c` is the text `\ud83c`, not an
    /// escape: the repair leaves it, and a body broken some other way stays a 400.
    #[test]
    fn an_escaped_backslash_is_text_and_other_breakage_is_still_refused() {
        let text = admit(&HeaderMap::new(), &with_tag(r"a\\ud83c")).expect("valid JSON");
        assert_eq!(tag_of(&text), r"a\ud83c");
        let mixed = with_tag(r"a\\ud83c \ud83c");
        assert_eq!(
            repair_lone_surrogates(&mixed).map(String::from_utf8),
            Some(Ok(String::from_utf8(with_tag(r"a\\ud83c \uFFFD")).unwrap()))
        );
        let mut broken = with_tag(r"\ud83c");
        broken.pop();
        assert_eq!(
            admit(&HeaderMap::new(), &broken).unwrap_err(),
            StatusCode::BAD_REQUEST
        );
    }
}
