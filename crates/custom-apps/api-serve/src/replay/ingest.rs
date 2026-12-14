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
//! { "v": 1, "rid": "<uuid>", "seq": 0, "b": "<build id>", "events": [ … rrweb events … ] }
//! ```
//!
//! optionally gzipped (`Content-Encoding: gzip`). `rid` names one page load;
//! `seq` orders its chunks. A gzipped body is stored exactly as received, so the
//! server pays for one inflate (to validate and count) and no deflate.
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
    #[serde(default)]
    events: Vec<Value>,
}

/// A chunk that passed every check, with the bytes to store.
#[derive(Debug)]
pub(super) struct Admitted {
    pub rid: Uuid,
    pub seq: u32,
    pub build: Option<String>,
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
    let chunk: Chunk = serde_json::from_slice(&json).map_err(|_| StatusCode::BAD_REQUEST)?;
    if chunk.v != WIRE_VERSION || chunk.seq > MAX_SEQ {
        return Err(StatusCode::BAD_REQUEST);
    }
    if chunk.events.is_empty() || chunk.events.len() > MAX_EVENTS {
        return Err(StatusCode::BAD_REQUEST);
    }
    if !chunk.events.iter().all(is_event) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let stored = if gzipped {
        body.to_vec()
    } else {
        deflate(&json)?
    };
    Ok(Admitted {
        rid: chunk.rid,
        seq: chunk.seq,
        build: chunk.b.filter(|b| is_build_id(b)),
        events: chunk.events,
        stored,
    })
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
    let screens = Screens::new(&origin.base_path, &origin.screen_params);
    let summary = summarize(&chunk.events, &screens);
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
}
