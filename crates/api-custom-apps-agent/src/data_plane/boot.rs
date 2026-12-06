//! `POST /api/projects/{project_id}/boot` — a custom app's first screen in one
//! request, each answer streamed as it finishes.
//!
//! A page that opens on N queries otherwise sends N requests, and each pays
//! the gate (auth, origin, membership, staging pin) and its own round trip
//! before its first byte of data. `/boot` takes the screen's queries together,
//! runs the gate once and answers each query on its own line:
//!
//! - Request: `{"v":1,"queries":[{"id","kind":"query"|"semantic","body"}]}`,
//!   at most [`MAX_ITEMS`] queries; a `body` is exactly what `/query` or
//!   `/semantic-query` takes. Anything else is a 400 before any query runs. A
//!   repeated `id` runs once, as its first occurrence.
//! - Response: `200 application/x-ndjson`, one line per id in completion
//!   order, `{"id","status","body"}`: the status and JSON body the single
//!   endpoint would have answered, success or error. An item that fails is
//!   its line, never a failed stream; the stream ends when every id has one.
//! - A gate refusal is the whole answer, exactly as `/query` gives it.
//!
//! **Same rules, same cache.** An item runs through the single endpoint's own
//! answer ([`answer_query`], [`answer_semantic`]) on the request the gate
//! admitted ([`Admitted`]), so the SQL rules, the row caps, the staging
//! partition and the reach scoping are theirs, and an item reads and writes
//! the result cache under the same namespace and key as its single request: a
//! boot item followed by the same `/query` is a hit. A semantic entry is keyed
//! on the body text, so a hit across the two needs the same bytes, which the
//! SDK sends for one query either way. Boot reads no `?refresh` and no
//! `?debug`: a first screen wants the cache, and never the compiled SQL.
//!
//! **Bounded.** At most [`CONCURRENCY`] items run at once, so one boot holds at
//! most as many warehouse connections, and Airhouse permits from the pod-wide
//! ceiling, as that many concurrent single requests would. An item that is a
//! cache hit holds none.
//!
//! **Streamed through the data-plane compression, not around it.** The route
//! sits in `data_plane_routes()` under `data_plane_compression()`: a streamed
//! body has no exact size, `DefaultPredicate` excludes only `text/event-stream`
//! (and images and gRPC), so NDJSON is compressed. That does not hold lines
//! back: the layer's encoder (`async-compression`'s `bufread` encoder under
//! tower-http) flushes whatever it has encoded each time the body stream is
//! pending, which is exactly between two items finishing, so every line leaves
//! as soon as it is written, compressed. `lib.rs`'s
//! `compression_tests::ndjson_lines_leave_compressed_as_they_are_written` pins
//! it. Keeping the compression matters: a first screen's lines are the same
//! JSON tables `/query` compresses.

use std::collections::HashSet;
use std::convert::Infallible;
use std::future::Future;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures::{Stream, StreamExt, stream};
use oxy_telemetry::sentry_surface::bind_hub_stream;
use oxy_workspace_request::custom_app_http::err_with_code;
use serde::Deserialize;
use serde_json::Value as JsonValue;
use serde_json::value::RawValue;
use tracing::{Instrument, info_span, instrument, warn};
use uuid::Uuid;

use super::admitted::Admitted;
use super::query::answer_query;
use super::semantic_query::{SemanticOpts, answer_semantic, reach_app};
use crate::CustomAppsAgentState;
use crate::custom_apps_gates::check_custom_app_read_gates;

/// The most queries one boot request carries.
pub(crate) const MAX_ITEMS: usize = 12;

/// The most items one boot request runs at once.
pub(crate) const CONCURRENCY: usize = 4;

/// The NDJSON media type the stream is answered with.
pub const NDJSON: &str = "application/x-ndjson";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BootRequest {
    v: u32,
    queries: Vec<BootItem>,
}

/// One query of a boot request. `body` is kept as the raw JSON text the
/// caller sent, so a semantic item is keyed on the same bytes its single
/// request would be.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BootItem {
    pub(crate) id: String,
    pub(crate) kind: Kind,
    pub(crate) body: Box<RawValue>,
}

/// Which single endpoint answers an item.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    /// `/query`.
    Query,
    /// `/semantic-query`.
    Semantic,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Query => "query",
            Kind::Semantic => "semantic",
        }
    }
}

/// Run a custom app's first-screen queries in one request.
///
/// Each item's answer is streamed as one NDJSON line when it finishes:
/// `{"id","status","body"}`, the status and body `/query` or
/// `/semantic-query` would have answered for that item's `body`.
#[utoipa::path(
    method(post),
    path = "/projects/{project_id}/boot",
    params(
        ("project_id" = Uuid, Path, description = "Project UUID")
    ),
    request_body(
        content = Object,
        description = "`v: 1` and up to 12 `queries`, each `{ id, kind: \"query\" | \"semantic\", body }` where `body` is the single endpoint's request body",
        example = json!({
            "v": 1,
            "queries": [
                {"id": "kpis", "kind": "semantic", "body": {"topic": "orders", "measures": ["orders.count"]}},
                {"id": "recent", "kind": "query", "body": {"sql": "SELECT id, status FROM orders LIMIT 20"}}
            ]
        })
    ),
    responses(
        (status = OK, description = "One `{ id, status, body }` line per query, in completion order", body = String, content_type = "application/x-ndjson"),
        (status = BAD_REQUEST, description = "Malformed envelope, `v` other than 1, or more than 12 queries"),
        (status = FORBIDDEN, description = "Origin check or org membership failed")
    ),
    security(
        ("BearerAuth" = [])
    )
)]
#[instrument(skip_all, fields(project_id = %project_id))]
pub async fn run_boot(
    State(state): State<CustomAppsAgentState>,
    Path(project_id): Path<Uuid>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // 1. The gate, once for every item and before the body is read, exactly
    //    as `/query` runs it: a refusal is the whole answer and nothing runs.
    let gate = match check_custom_app_read_gates(&headers, project_id).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    // 2. The envelope. Malformed, another version or too many: a 400 before
    //    any item runs.
    let items = match parse_boot(&body) {
        Ok(items) => items,
        Err(resp) => return resp,
    };
    // 3. The viewer's reach, for every app a reach-scoped item names, before
    //    any item runs; each item then reads it from the request.
    let admitted = Arc::new(Admitted::new(state, gate, project_id));
    read_reach(&admitted, &items).await;
    // 4. The items, at most `CONCURRENCY` at a time, a line as each finishes.
    let run = move |kind: Kind, body: Box<RawValue>| answer(Arc::clone(&admitted), kind, body);
    ndjson(lines(items, run))
}

/// The items of a boot `body`, each id once, or the 400 the request answers.
pub(crate) fn parse_boot(body: &[u8]) -> Result<Vec<BootItem>, Response> {
    let request: BootRequest = serde_json::from_slice(body).map_err(|e| {
        err_with_code(
            StatusCode::BAD_REQUEST,
            format!("invalid boot request: {e}"),
            "boot_request_invalid",
        )
    })?;
    if request.v != 1 {
        return Err(err_with_code(
            StatusCode::BAD_REQUEST,
            format!(
                "unsupported body version: {} (only 1 is supported)",
                request.v
            ),
            "unsupported_version",
        ));
    }
    if request.queries.len() > MAX_ITEMS {
        return Err(err_with_code(
            StatusCode::BAD_REQUEST,
            format!(
                "a boot request carries at most {MAX_ITEMS} queries, not {}",
                request.queries.len()
            ),
            "boot_too_many_queries",
        ));
    }
    let mut seen = HashSet::new();
    Ok(request
        .queries
        .into_iter()
        .filter(|item| seen.insert(item.id.clone()))
        .collect())
}

/// Read the viewer's reach in every app a reach-scoped semantic item names.
async fn read_reach(admitted: &Admitted, items: &[BootItem]) {
    let apps: HashSet<Option<Uuid>> = items
        .iter()
        .filter(|item| item.kind == Kind::Semantic)
        .filter_map(|item| reach_app(item.body.get().as_bytes()))
        .collect();
    for app in apps {
        admitted.reach(app).await;
    }
}

/// One item's answer: the single endpoint's, on the admitted request.
async fn answer(admitted: Arc<Admitted>, kind: Kind, body: Box<RawValue>) -> Response {
    let body = body.get().as_bytes();
    match kind {
        Kind::Query => answer_query(&admitted, body, false).await,
        Kind::Semantic => answer_semantic(&admitted, body, SemanticOpts::default()).await,
    }
}

/// Every item's line, in completion order, at most [`CONCURRENCY`] items in
/// flight. Each item's span is opened here, under the handler's, because the
/// body is polled after the handler has returned.
pub(crate) fn lines<F, Fut>(items: Vec<BootItem>, answer: F) -> impl Stream<Item = Bytes> + Send
where
    F: Fn(Kind, Box<RawValue>) -> Fut,
    Fut: Future<Output = Response> + Send + 'static,
{
    let pending: Vec<_> = items
        .into_iter()
        .map(|BootItem { id, kind, body }| {
            let span = info_span!("custom_app.boot_item", id = %id, kind = kind.name());
            let answered = answer(kind, body);
            async move { line(&id, answered.await).await }.instrument(span)
        })
        .collect();
    stream::iter(pending).buffer_unordered(CONCURRENCY)
}

/// The NDJSON response over `lines`, carrying the request's Sentry hub across
/// every poll: the body is polled after the handler's hub has unwound. Fused,
/// because the compression encoder polls the body once more after it ends.
fn ndjson(lines: impl Stream<Item = Bytes> + Send + 'static) -> Response {
    let lines = bind_hub_stream(lines.fuse(), sentry::Hub::current());
    (
        [(header::CONTENT_TYPE, NDJSON)],
        Body::from_stream(lines.map(Ok::<_, Infallible>)),
    )
        .into_response()
}

/// `{"id":…,"status":…,"body":…}\n` for one item's answer.
async fn line(id: &str, answer: Response) -> Bytes {
    let status = answer.status();
    let json = answer
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    match axum::body::to_bytes(answer.into_body(), usize::MAX).await {
        Ok(body) => frame(id, status, &embeddable(status, json, body)),
        Err(e) => {
            warn!(error = %e, "boot item: its answer could not be read");
            frame(
                id,
                StatusCode::INTERNAL_SERVER_ERROR,
                br#"{"message":"the answer could not be read"}"#,
            )
        }
    }
}

/// `body` as it can sit inside a line. A success is embedded as the bytes it
/// was answered (or cached) with: serde's compact output, one line of JSON,
/// never re-serialised. Anything else is checked, and re-encoded on one line
/// when it is not already one line of JSON: an empty body is `null`, a body
/// that is not JSON its text as a JSON string.
pub(crate) fn embeddable(status: StatusCode, json: bool, body: Bytes) -> Bytes {
    let one_line = !body.is_empty() && !body.contains(&b'\n');
    let trusted =
        status.is_success() || serde_json::from_slice::<serde::de::IgnoredAny>(&body).is_ok();
    if json && one_line && trusted {
        return body;
    }
    if body.is_empty() {
        return Bytes::from_static(b"null");
    }
    let value = serde_json::from_slice::<JsonValue>(&body)
        .unwrap_or_else(|_| JsonValue::String(String::from_utf8_lossy(&body).into_owned()));
    Bytes::from(value.to_string())
}

/// One NDJSON line. `body` is already one line of JSON.
pub(crate) fn frame(id: &str, status: StatusCode, body: &[u8]) -> Bytes {
    let id = JsonValue::String(id.to_owned()).to_string();
    let mut line = Vec::with_capacity(body.len() + id.len() + 32);
    line.extend_from_slice(b"{\"id\":");
    line.extend_from_slice(id.as_bytes());
    line.extend_from_slice(b",\"status\":");
    line.extend_from_slice(status.as_str().as_bytes());
    line.extend_from_slice(b",\"body\":");
    line.extend_from_slice(body);
    line.extend_from_slice(b"}\n");
    Bytes::from(line)
}

#[cfg(test)]
#[path = "boot_tests.rs"]
mod tests;
