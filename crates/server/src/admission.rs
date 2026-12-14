//! HTTP admission control: what one replica takes on before it sheds.
//!
//! Two budgets, because the two kinds of traffic hold a slot for different
//! lengths of time and cost different things while they do.
//!
//! **Requests.** A request holds a slot until its response head exists.
//!
//! 1. **Replica ceiling** (`OXY_MAX_INFLIGHT_REQUESTS`, default 1024). Above
//!    it, new requests are shed with `503 + Retry-After`, so a spike backs off
//!    instead of running a replica out of memory and taking its neighbours'
//!    share of the load with it.
//! 2. **Per-workspace share** (`OXY_MAX_INFLIGHT_PER_WORKSPACE`, default a
//!    quarter of the ceiling, floor 64). One workspace cannot hold more than
//!    its share, so one noisy tenant cannot 503 everyone else while the
//!    replica still has room.
//!
//! **Event streams.** A `GET` that asks for `text/event-stream` is a
//! subscription: its head is written in milliseconds and its body lives until
//! the tab closes, hours later. Counted as a request it was released at the
//! head, so nothing bounded how many a replica held open; counted as a request
//! for its whole life, a room of idle tabs would shed real work. So it is
//! both: a request until its head, like any other, and from the head on a
//! stream, with a budget of its own held until the stream ends:
//!
//! 3. **Replica stream ceiling** (`OXY_MAX_INFLIGHT_STREAMS`, default four
//!    times the request ceiling). An idle stream costs a socket, a task and a
//!    periodic wake-up, so the bound is memory and descriptors, not CPU.
//! 4. **Per-workspace stream share** (`OXY_MAX_INFLIGHT_STREAMS_PER_WORKSPACE`,
//!    default a quarter of the stream ceiling, floor 64).
//!
//! The opener reserves its stream slot before its handler runs, so a replica
//! at the stream ceiling refuses without doing the handler's work, and keeps
//! the slot only if the response really is an event stream. The `Accept`
//! header is the client's, so it can only add a ceiling to a request, never
//! take one away: every request is charged to the request budget whatever it
//! says it accepts.
//!
//! A `POST` that answers as an event stream (a run, a streaming function
//! call) is work with an end of its own. It stays a request.
//!
//! Health and liveness probes are never shed: shedding them makes the load
//! balancer evict a replica that is merely busy, the opposite of what a
//! ceiling is for.
//!
//! Every refusal is counted in `oxy_http_admission_shed_total{oxy_reason}`,
//! and the streams held open in `oxy_http_open_streams`
//! (`internal-docs/platform-metrics.md`).
//!
//! **This bounds concurrency, not arrival rate, and nothing in front of it
//! bounds the rate.** The load balancer's firewall limits one sign-in route
//! per address and nothing else, so a caller who finishes quickly can send as
//! many requests a second as the replica can answer. A general rate limit is
//! an open item (`internal-docs/scalability.md`, "Known ceilings").
//!
//! **The workspace key is the request's word, not an identity.** This layer
//! sits outside the auth and workspace middleware, because it has to shed
//! before routing or proxy work, so the per-workspace key is the
//! `workspace_id` in the URL. A caller can therefore reserve slots against any
//! workspace id, one it cannot access included, and hold each for as long as
//! the auth refusal behind it takes. That is accepted rather than moving the
//! accounting after auth, and it is bounded twice: workspace ids are v4 UUIDs,
//! which cannot be guessed or listed, and a slot taken from a workspace's
//! share is also taken from the replica's ceiling, so the ceiling caps the
//! damage and one caller cannot starve many workspaces at once. A stream slot
//! is the stricter case, because it is held only while a stream is open, and
//! an unauthenticated open is refused before any stream starts. So the shares
//! are fairness between tenants under the ceiling, not a quota per identity.

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use dashmap::DashMap;
use futures::StreamExt;
use oxy_surface_core::config::BootConfig;
use oxy_telemetry::metrics::record;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

/// One ceiling and the per-workspace share under it. There are two in a
/// process, [`requests`] and [`streams`], and they share no slots.
struct Budget {
    replica: Arc<Semaphore>,
    per_workspace: usize,
    /// Live per-workspace counts. An entry is removed when it reaches zero, so
    /// the map is bounded by the workspaces active right now.
    workspaces: DashMap<Uuid, usize>,
    /// The `oxy.reason` a refusal at each bound is counted under.
    replica_reason: &'static str,
    workspace_reason: &'static str,
}

/// A slot in a [`Budget`]: one of the replica's permits and, for a request
/// that names a workspace, one of that workspace's. Both come back on drop.
struct Slot {
    _workspace: Option<WorkspaceGuard>,
    _replica: OwnedSemaphorePermit,
}

impl Budget {
    fn new(
        ceiling: usize,
        per_workspace: usize,
        replica_reason: &'static str,
        workspace_reason: &'static str,
    ) -> Self {
        Self {
            replica: Arc::new(Semaphore::new(ceiling)),
            per_workspace,
            workspaces: DashMap::new(),
            replica_reason,
            workspace_reason,
        }
    }

    /// Take a slot, or the reason there is none. The workspace share is
    /// checked first, so a tenant over its share is shed while the replica
    /// still has room; the replica's ceiling is the hard stop behind it.
    fn admit(&'static self, workspace: Option<Uuid>) -> Result<Slot, &'static str> {
        let guard = match workspace {
            Some(ws) => Some(self.enter_workspace(ws).ok_or(self.workspace_reason)?),
            None => None,
        };
        // A refusal here drops `guard`, which gives the workspace its slot back.
        let permit = Arc::clone(&self.replica)
            .try_acquire_owned()
            .map_err(|_| self.replica_reason)?;
        Ok(Slot {
            _workspace: guard,
            _replica: permit,
        })
    }

    /// Reserve one of `ws`'s slots, or `None` if it is at its share.
    fn enter_workspace(&'static self, ws: Uuid) -> Option<WorkspaceGuard> {
        let mut count = self.workspaces.entry(ws).or_insert(0);
        if *count >= self.per_workspace {
            return None; // shard lock released on return; nothing reserved
        }
        *count += 1;
        drop(count); // release the shard lock before awaiting downstream
        Some(WorkspaceGuard {
            counts: &self.workspaces,
            workspace: ws,
        })
    }
}

/// Gives a workspace its slot back on drop, and removes its entry at zero.
struct WorkspaceGuard {
    counts: &'static DashMap<Uuid, usize>,
    workspace: Uuid,
}

impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        let now_zero = match self.counts.get_mut(&self.workspace) {
            Some(mut n) => {
                *n = n.saturating_sub(1);
                *n == 0
            }
            None => false,
        }; // release the shard lock before remove_if
        if now_zero {
            self.counts.remove_if(&self.workspace, |_, &v| v == 0);
        }
    }
}

/// The request budget of this process (read once).
fn requests() -> &'static Budget {
    static BUDGET: OnceLock<Budget> = OnceLock::new();
    BUDGET.get_or_init(|| {
        let cfg = BootConfig::current().admission;
        tracing::info!(
            max_inflight = cfg.max_inflight,
            per_workspace = cfg.per_workspace,
            "admission control: request ceilings"
        );
        Budget::new(
            cfg.max_inflight,
            cfg.per_workspace,
            record::HTTP_ADMISSION_SHED_GLOBAL,
            record::HTTP_ADMISSION_SHED_WORKSPACE,
        )
    })
}

/// The event-stream budget of this process (read once).
fn streams() -> &'static Budget {
    static BUDGET: OnceLock<Budget> = OnceLock::new();
    BUDGET.get_or_init(|| {
        let cfg = BootConfig::current().admission;
        tracing::info!(
            max_streams = cfg.max_streams,
            per_workspace = cfg.streams_per_workspace,
            "admission control: event-stream ceilings"
        );
        Budget::new(
            cfg.max_streams,
            cfg.streams_per_workspace,
            record::HTTP_ADMISSION_SHED_STREAM_GLOBAL,
            record::HTTP_ADMISSION_SHED_STREAM_WORKSPACE,
        )
    })
}

/// The exemption decision: a `GET` to a probe path. Method-gated like the
/// span layer, so a `POST /api/health` flood is a client's traffic and stays
/// under the ceiling.
fn is_probe_request(method: &Method, path: &str) -> bool {
    method == Method::GET && is_probe(path)
}

/// Probes that must always be served regardless of load: the paths the
/// telemetry layer treats as probes (one list, `oxy_telemetry::http_trace`)
/// plus `/api/version`. The bare forms are kept for the pre-`/api` shape.
fn is_probe(path: &str) -> bool {
    oxy_telemetry::http_trace::is_probe(path)
        || matches!(
            path,
            "/api/version" | "/health" | "/ready" | "/live" | "/version" | "/healthz" | "/readyz"
        )
}

/// Whether the request opens an event stream: a `GET` whose `Accept` names
/// `text/event-stream`. `EventSource` and every first-party stream client send
/// it. A client that leaves it off is counted as a request only, which is
/// what it was before streams had a budget. One that adds it to an ordinary
/// `GET` reserves a stream slot it gives back at the head, on top of the
/// request slot every request holds: the header is the client's word, so it
/// may add a ceiling and never removes one.
fn opens_event_stream(method: &Method, headers: &HeaderMap) -> bool {
    method == Method::GET
        && headers
            .get_all(header::ACCEPT)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .any(is_event_stream)
}

/// Whether one media type, parameters and all (`text/event-stream;q=0.9`,
/// `text/event-stream; charset=utf-8`), is the event-stream type.
fn is_event_stream(media_type: &str) -> bool {
    media_type
        .split(';')
        .next()
        .is_some_and(|essence| essence.trim().eq_ignore_ascii_case("text/event-stream"))
}

/// The workspace id in an `/api/{workspace_id}/...` path, if any. Non-workspace
/// paths (`/api/orgs/...`, `/ide`, static) return `None` and skip per-tenant
/// accounting (they fall under the replica's ceiling only).
fn workspace_id_from_path(path: &str) -> Option<Uuid> {
    Uuid::parse_str(path.strip_prefix("/api/")?.split('/').next()?).ok()
}

/// Axum middleware. Place it OUTSIDE `enforce_role` (so it sheds before routing /
/// proxy work) but inside CORS (so the 503 still carries CORS headers).
pub async fn admission_control(req: Request, next: Next) -> Response {
    admit(req, next, requests(), streams()).await
}

/// [`admission_control`] over the two budgets it is given, so a test can run
/// the whole decision against ceilings of its own.
async fn admit(
    req: Request,
    next: Next,
    requests: &'static Budget,
    streams: &'static Budget,
) -> Response {
    let path = req.uri().path();
    if is_probe_request(req.method(), path) {
        return next.run(req).await;
    }
    // The workspace id is the URL's, not yet authenticated: see "The workspace
    // key is the request's word" in the module doc.
    let workspace = workspace_id_from_path(path);

    // Every request is charged here, a stream opener included: until its head
    // exists it is a handler running like any other.
    let request_slot = match requests.admit(workspace) {
        Ok(slot) => slot,
        Err(reason) => return shed(reason),
    };
    if !opens_event_stream(req.method(), req.headers()) {
        // The slot lives until the response head exists.
        return next.run(req).await;
    }
    // Reserved before the handler, so a replica at its stream ceiling refuses
    // without running it.
    let stream_slot = match streams.admit(workspace) {
        Ok(slot) => slot,
        Err(reason) => return shed(reason),
    };
    let response = next.run(req).await;
    // The head exists: the request is over, and only the stream is held.
    drop(request_slot);
    hold_for_stream(response, stream_slot)
}

/// Keep `slot` for as long as `response` is an open event stream.
///
/// A response that is not one (a refusal, a JSON answer to a client that only
/// offered the type) gives the slot back here, at its head, like a request.
/// For a stream the slot moves into the body, so it comes back when the
/// stream ends or the client goes away, whichever is first: hyper drops the
/// body in both cases.
fn hold_for_stream(response: Response, slot: Slot) -> Response {
    let is_stream = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(is_event_stream);
    if !is_stream {
        return response;
    }
    let open = OpenStream::new(slot);
    response.map(|body| {
        Body::from_stream(body.into_data_stream().inspect(move |_| {
            // Nothing to do per chunk: the closure exists to own `open`, so
            // the slot and the gauge live exactly as long as the body.
            let _ = &open;
        }))
    })
}

/// An event stream being held open: its slot, and its place in
/// `oxy_http_open_streams`. A guard rather than a pair of calls, so a stream
/// its client abandoned still comes off the count.
struct OpenStream(#[allow(dead_code)] Slot);

impl OpenStream {
    fn new(slot: Slot) -> Self {
        record::http_open_streams(1);
        Self(slot)
    }
}

impl Drop for OpenStream {
    fn drop(&mut self) {
        record::http_open_streams(-1);
    }
}

/// Refuse a request at a ceiling. `reason` is the bound that refused it, one
/// of `record::HTTP_ADMISSION_SHED_REASONS`.
fn shed(reason: &'static str) -> Response {
    record::http_admission_shed(reason);
    let n = shed_total().fetch_add(1, Ordering::Relaxed) + 1;
    // Throttle the warn so sustained overload doesn't drown the log.
    if n == 1 || n.is_multiple_of(256) {
        tracing::warn!(
            shed_total = n,
            reason,
            "admission control: shedding load (503 + Retry-After)"
        );
    }
    let mut resp = (
        StatusCode::SERVICE_UNAVAILABLE,
        "server is busy; please retry shortly",
    )
        .into_response();
    resp.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
    resp
}

/// Requests shed since process start, for the warn throttle. The exported
/// count is `oxy_http_admission_shed_total`.
fn shed_total() -> &'static AtomicU64 {
    static N: AtomicU64 = AtomicU64::new(0);
    &N
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_are_exempt_from_shedding() {
        for p in [
            "/api/health",
            "/api/ready",
            "/api/live",
            "/api/version",
            "/health",
            "/ready",
            "/live",
            "/version",
            "/healthz",
            "/readyz",
        ] {
            assert!(is_probe(p), "{p} must be exempt from admission control");
        }
        for p in ["/api/x/threads", "/api/x/analytics/runs", "/ide", "/"] {
            assert!(!is_probe(p), "{p} must be subject to admission control");
        }
    }

    #[test]
    fn only_a_get_to_a_probe_path_is_exempt() {
        use axum::http::Method;
        assert!(is_probe_request(&Method::GET, "/api/live"));
        assert!(
            !is_probe_request(&Method::POST, "/api/live"),
            "a client's 405 is shed like any request"
        );
        assert!(!is_probe_request(&Method::HEAD, "/api/health"));
        assert!(!is_probe_request(&Method::GET, "/api/x/threads"));
    }

    #[test]
    fn workspace_id_extracted_only_from_api_workspace_paths() {
        let ws = "d9830be4-c6a4-4e3a-9b21-000000000001";
        let parsed = Uuid::parse_str(ws).unwrap();
        assert_eq!(
            workspace_id_from_path(&format!("/api/{ws}/analytics/runs")),
            Some(parsed)
        );
        assert_eq!(workspace_id_from_path(&format!("/api/{ws}")), Some(parsed));
        // Org routes + non-api + non-uuid → no per-tenant accounting.
        assert_eq!(workspace_id_from_path("/api/orgs/acme/onboarding"), None);
        assert_eq!(workspace_id_from_path("/ide"), None);
        assert_eq!(workspace_id_from_path("/healthz"), None);
    }

    /// A budget of its own, leaked like the process-wide ones are held: the
    /// guards borrow it for `'static`.
    fn budget(ceiling: usize, per_workspace: usize) -> &'static Budget {
        Box::leak(Box::new(Budget::new(
            ceiling,
            per_workspace,
            "replica",
            "workspace",
        )))
    }

    #[test]
    fn a_workspace_slot_is_reserved_and_released() {
        let ws = Uuid::parse_str("d9830be4-c6a4-4e3a-9b21-000000000002").unwrap();
        let b = budget(8, 2);
        // Under its share: reserve succeeds; count reflects it.
        let g1 = b.admit(Some(ws)).expect("first slot");
        let g2 = b.admit(Some(ws)).expect("second slot");
        assert_eq!(*b.workspaces.get(&ws).unwrap(), 2);
        // At its share: refused by the workspace bound, count unchanged.
        assert_eq!(b.admit(Some(ws)).err(), Some("workspace"));
        assert_eq!(*b.workspaces.get(&ws).unwrap(), 2);
        // Another workspace is not affected by this one being full.
        assert!(b.admit(Some(Uuid::new_v4())).is_ok());
        // Releasing frees slots; the entry is removed at zero.
        drop(g1);
        drop(g2);
        assert!(b.workspaces.get(&ws).is_none(), "entry removed at zero");
    }

    /// The replica's ceiling refuses when the share has room, and a refusal
    /// there must not leave the workspace holding the slot it reserved first.
    #[test]
    fn a_refusal_at_the_replica_ceiling_returns_the_workspace_slot() {
        let ws = Uuid::new_v4();
        let b = budget(1, 4);
        let held = b.admit(None).expect("the only slot");
        assert_eq!(b.admit(Some(ws)).err(), Some("replica"));
        assert!(
            b.workspaces.get(&ws).is_none(),
            "the workspace's reservation is undone when the replica refuses"
        );
        drop(held);
        assert!(b.admit(Some(ws)).is_ok(), "the slot came back");
    }

    #[test]
    fn only_a_get_that_accepts_an_event_stream_is_a_stream() {
        let accept = |value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT, HeaderValue::from_static(value));
            headers
        };
        for value in [
            "text/event-stream",
            "Text/Event-Stream",
            "text/event-stream;q=0.9",
            "application/json, text/event-stream",
        ] {
            assert!(opens_event_stream(&Method::GET, &accept(value)), "{value}");
        }
        for value in ["application/json", "*/*", "text/event-streams", "text/html"] {
            assert!(!opens_event_stream(&Method::GET, &accept(value)), "{value}");
        }
        assert!(!opens_event_stream(&Method::GET, &HeaderMap::new()));
        assert!(
            !opens_event_stream(&Method::POST, &accept("text/event-stream")),
            "a POST that answers as a stream is work, and stays a request"
        );
    }

    fn response(content_type: &'static str, body: Body) -> Response {
        let mut response = Response::new(body);
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        response
    }

    /// The point of the stream budget: the slot outlives the response head and
    /// comes back when the body does, whether it ended or was abandoned.
    #[tokio::test]
    async fn an_event_stream_keeps_its_slot_until_its_body_is_dropped() {
        let b = budget(1, 1);
        let slot = b.admit(None).expect("the only slot");
        let stream = hold_for_stream(
            response(
                "text/event-stream; charset=utf-8",
                Body::from("data: one\n\n"),
            ),
            slot,
        );
        assert_eq!(
            b.admit(None).err(),
            Some("replica"),
            "the head exists, and the stream still holds the slot"
        );

        // The body still reads as what the handler wrote.
        let (parts, body) = stream.into_parts();
        assert_eq!(parts.status, StatusCode::OK);
        let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        assert_eq!(&bytes[..], b"data: one\n\n");

        assert!(
            b.admit(None).is_ok(),
            "the body is gone, so the slot is back"
        );
    }

    /// A stream opener answered with something else (a 401, a JSON body) is
    /// over at its head, and must not hold a stream slot past it.
    #[tokio::test]
    async fn a_response_that_is_not_a_stream_gives_the_slot_back_at_its_head() {
        let b = budget(1, 1);
        let slot = b.admit(None).expect("the only slot");
        let refused = hold_for_stream(response("application/json", Body::from("{}")), slot);
        assert!(
            b.admit(None).is_ok(),
            "nothing is streaming, so nothing is held"
        );
        drop(refused);
    }

    /// A router behind the middleware, with budgets of its own: one event
    /// stream that never ends, and one ordinary route.
    fn app(requests: &'static Budget, streams: &'static Budget) -> axum::Router {
        use axum::response::sse::{Event, Sse};
        use std::convert::Infallible;

        axum::Router::new()
            .route(
                "/api/events",
                axum::routing::get(|| async {
                    Sse::new(futures::stream::pending::<Result<Event, Infallible>>())
                }),
            )
            .route("/api/thing", axum::routing::get(|| async { "ok" }))
            .layer(axum::middleware::from_fn(move |req, next| {
                admit(req, next, requests, streams)
            }))
    }

    async fn get(app: &axum::Router, uri: &str, accept: Option<&'static str>) -> Response {
        use tower::ServiceExt;

        let mut request = axum::http::Request::get(uri);
        if let Some(accept) = accept {
            request = request.header(header::ACCEPT, accept);
        }
        app.clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .expect("the router answers")
    }

    /// The whole decision, end to end: open streams fill their own budget and
    /// are refused past it, while requests go on being served; closing a
    /// stream makes room for the next.
    #[tokio::test]
    async fn open_streams_fill_their_own_budget_and_leave_requests_alone() {
        let app = app(budget(4, 4), budget(1, 1));
        let sse = Some("text/event-stream");

        let first = get(&app, "/api/events", sse).await;
        assert_eq!(first.status(), StatusCode::OK);

        // The first stream's head was written long ago; it still holds the
        // one stream slot, so a second is refused, and told when to retry.
        let second = get(&app, "/api/events", sse).await;
        assert_eq!(second.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(second.headers()[header::RETRY_AFTER], "1");

        // Requests have a budget of their own, and it is untouched.
        for _ in 0..8 {
            assert_eq!(get(&app, "/api/thing", None).await.status(), StatusCode::OK);
        }

        // The client goes away: hyper drops the body, and the slot with it.
        drop(first);
        assert_eq!(get(&app, "/api/events", sse).await.status(), StatusCode::OK);
    }

    /// The `Accept` header is the client's, so it must not move a request out
    /// from under the request ceiling: with no request slot left, a stream
    /// opener and an ordinary `GET` that merely claims to be one are both
    /// refused, and neither is left holding a stream slot.
    #[tokio::test]
    async fn accepting_an_event_stream_does_not_escape_the_request_ceiling() {
        let requests = budget(1, 1);
        let streams = budget(2, 2);
        let app = app(requests, streams);
        let busy = requests.admit(None).expect("the only request slot");

        for uri in ["/api/thing", "/api/events"] {
            for accept in [None, Some("text/event-stream")] {
                assert_eq!(
                    get(&app, uri, accept).await.status(),
                    StatusCode::SERVICE_UNAVAILABLE,
                    "{uri} accepting {accept:?}"
                );
            }
        }
        assert_eq!(
            streams.replica.available_permits(),
            2,
            "a request refused at the request ceiling reserved no stream slot"
        );

        drop(busy);
        assert_eq!(
            get(&app, "/api/events", Some("text/event-stream"))
                .await
                .status(),
            StatusCode::OK
        );
    }

    /// An open stream holds a stream slot and nothing else: its request slot
    /// came back at the head, so idle tabs never shed ordinary requests.
    #[tokio::test]
    async fn an_open_stream_gives_its_request_slot_back_at_the_head() {
        let requests = budget(1, 1);
        let streams = budget(2, 2);
        let app = app(requests, streams);
        let sse = Some("text/event-stream");

        let first = get(&app, "/api/events", sse).await;
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(
            requests.replica.available_permits(),
            1,
            "the stream is open and the one request slot is free"
        );
        assert_eq!(get(&app, "/api/thing", None).await.status(), StatusCode::OK);

        // An ordinary `GET` that only claims the type holds no stream slot
        // past its head: with its response still alive, one of the two stream
        // slots is the open stream's and the other is free.
        let claimed = get(&app, "/api/thing", sse).await;
        assert_eq!(claimed.status(), StatusCode::OK);
        assert_eq!(streams.replica.available_permits(), 1);
        drop(claimed);

        drop(first);
        assert_eq!(streams.replica.available_permits(), 2);
    }
}
