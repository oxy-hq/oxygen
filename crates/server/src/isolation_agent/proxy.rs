//! The model proxy: an Anthropic-compatible `POST /v1/messages` an isolated
//! environment calls with `ANTHROPIC_BASE_URL`, and nothing else.
//!
//! The handler is thin: it checks the run's token ([`super::token`]), asks the
//! call gate (the org's kill switch), forwards the body to the provider with
//! the workspace's key, and streams the answer back unchanged. It reads the
//! counts off the answer as it passes ([`super::usage`]) and tells the gate
//! once, as `Surface("isolation_agent")`, which lands in
//! `workspace_llm_usage_daily` like every other surface's calls.
//!
//! The guest never holds the key: the token it holds names a run and expires
//! with it. A request whose token is unknown, expired or revoked is a 401
//! before anything leaves this process. The token is checked against the
//! shared store ([`crate::isolation_run_tokens`]), so any worker accepts any
//! run's token; the run, org and workspace come from the stored row, and the
//! key is resolved from the workspace that row names.

use std::sync::Arc;

use agentic_core::llm::{LlmCallGate, LlmCallSource, LlmCaller};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Extension, RawQuery, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use futures::StreamExt;
use oxy_http::{SendError, SendGuarded};
use serde::Deserialize;
use tokio::sync::{Semaphore, mpsc};

use super::credential::{ApiKey, ModelCredentials};
use super::usage::UsageTap;
use crate::isolation_run_tokens::{self, RunScope, RunTokenStore, TokenError};

/// Who the call gate and the usage table are told is calling.
pub const SOURCE: &str = "isolation_agent";
/// The largest request body: a long agent conversation, not a file upload.
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const DEFAULT_VERSION: &str = "2023-06-01";
/// How many requests the listener works on at once, all runs together, unless
/// `OXY_ISOLATION_PROXY_MAX_IN_FLIGHT` says otherwise. A slot is held while
/// the body is read and until the provider's headers arrive (a stream's body
/// is sent after the slot is given back), so each holds up to
/// [`MAX_BODY_BYTES`]: 16 slots bound that at 512 MiB.
pub const DEFAULT_MAX_IN_FLIGHT: usize = 16;
/// The most slots the setting may ask for: 128 bodies is 4 GiB.
pub const MAX_IN_FLIGHT_CEILING: usize = 128;
/// `anthropic-beta` values that switch on a tool the provider runs on its own
/// servers or a connector it opens itself. Dropped before forwarding; the
/// body check ([`super::scan::refusal`]) is what holds the line.
const SERVER_SIDE_BETAS: &[&str] = &[
    "mcp-client",
    "code-execution",
    "web-fetch",
    "web-search",
    "computer-use",
    "files-api",
];

/// What the handler needs.
#[derive(Clone)]
pub struct ProxyState {
    pub tokens: Arc<dyn RunTokenStore>,
    /// The workspace's key, resolved per call for the workspace the token's
    /// row names.
    pub credentials: Arc<dyn ModelCredentials>,
    pub gate: Arc<dyn LlmCallGate>,
    pub client: reqwest::Client,
    /// The provider's base URL, without a trailing slash.
    pub upstream: String,
    /// Bounds the requests in flight: see [`DEFAULT_MAX_IN_FLIGHT`].
    pub in_flight: Arc<Semaphore>,
}

impl ProxyState {
    pub fn new(
        tokens: Arc<dyn RunTokenStore>,
        credentials: Arc<dyn ModelCredentials>,
        gate: Arc<dyn LlmCallGate>,
        client: reqwest::Client,
        upstream: String,
    ) -> Self {
        Self {
            tokens,
            credentials,
            gate,
            client,
            upstream,
            in_flight: Arc::new(Semaphore::new(DEFAULT_MAX_IN_FLIGHT)),
        }
    }

    /// The same state with `slots` requests in flight at most.
    pub fn with_max_in_flight(self, slots: usize) -> Self {
        Self {
            in_flight: Arc::new(Semaphore::new(slots)),
            ..self
        }
    }
}

/// What the middleware found out about the caller, for the handler.
#[derive(Clone)]
struct Authed {
    scope: RunScope,
    token_hash: [u8; 32],
}

/// The routes: one, and a 404 for every other path.
pub fn router(state: ProxyState) -> Router {
    Router::new()
        .route("/v1/messages", post(messages))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .with_state(state)
}

fn refuse(status: StatusCode, why: &str) -> Response {
    let body = serde_json::json!({
        "type": "error",
        "error": { "type": "oxy_proxy_error", "message": why },
    });
    (status, axum::Json(body)).into_response()
}

/// The token a caller sent: `x-api-key` or `Authorization: Bearer`.
fn presented_token(headers: &HeaderMap) -> Option<&str> {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    bearer.or_else(|| headers.get("x-api-key").and_then(|v| v.to_str().ok()))
}

/// The token is checked, and a slot taken, before the body is read: a caller
/// with no live token costs the process nothing but this header read.
async fn authenticate(
    State(state): State<ProxyState>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(token) = presented_token(request.headers()) else {
        return refuse(StatusCode::UNAUTHORIZED, "unauthorized");
    };
    let (token_hash, scope) =
        match isolation_run_tokens::verify(&*state.tokens, token, chrono::Utc::now()).await {
            Ok(found) => found,
            Err(TokenError::Unavailable) => {
                return refuse(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "the token could not be checked",
                );
            }
            Err(_) => return refuse(StatusCode::UNAUTHORIZED, "unauthorized"),
        };
    let Ok(_slot) = state.in_flight.clone().try_acquire_owned() else {
        oxy_telemetry::metrics::record::isolation_proxy_busy();
        return refuse(StatusCode::TOO_MANY_REQUESTS, "too many requests in flight");
    };
    request
        .extensions_mut()
        .insert(Authed { scope, token_hash });
    next.run(request).await
}

/// The two fields of a request the proxy reads. Everything else is checked
/// by [`super::scan`] and passes by.
#[derive(Deserialize)]
struct Peek {
    model: Option<String>,
    stream: Option<bool>,
}

async fn messages(
    State(state): State<ProxyState>,
    Extension(Authed { scope, token_hash }): Extension<Authed>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Response {
    let Ok(peek) = serde_json::from_slice::<Peek>(&body) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "the body is not a messages request",
        );
    };
    match super::scan::refusal(&body) {
        Ok(None) => {}
        Ok(Some(why)) => return refuse(StatusCode::BAD_REQUEST, why),
        Err(_) => {
            return refuse(
                StatusCode::BAD_REQUEST,
                "the body is not a messages request",
            );
        }
    }
    let asked = peek.model.clone().unwrap_or_else(|| "default".to_string());
    let streaming = peek.stream == Some(true);
    let caller = LlmCaller {
        workspace_id: scope.workspace_id,
        source: LlmCallSource::Surface(SOURCE),
    };
    if let Err(refusal) = state.gate.admit(&caller).await {
        tracing::warn!(run_id = %scope.run_id, %refusal, "isolation agent: model call refused by the gate");
        return refuse(StatusCode::SERVICE_UNAVAILABLE, &refusal.to_string());
    }
    let key = match state.credentials.credential(scope.workspace_id).await {
        Ok(key) => key,
        Err(e) => {
            tracing::warn!(run_id = %scope.run_id, error = %e, "isolation agent: no model key for the run's workspace");
            return refuse(StatusCode::SERVICE_UNAVAILABLE, "no model credential");
        }
    };
    let call = Call {
        scope,
        caller,
        asked,
        token_hash,
    };
    let sink = Sink {
        gate: state.gate.clone(),
        tokens: state.tokens.clone(),
    };
    match forward(&state, &headers, query.as_deref(), body, &key).await {
        Ok(upstream) if streaming && upstream.status().is_success() => {
            stream_back(sink, call, upstream)
        }
        Ok(upstream) => whole_back(sink, call, upstream).await,
        Err(e) => {
            tracing::warn!(run_id = %call.scope.run_id, error = %e, "isolation agent: provider unreachable");
            sink.record(&call, UsageTap::default().into_usage(&call.asked, true))
                .await;
            refuse(
                StatusCode::BAD_GATEWAY,
                "the model provider could not be reached",
            )
        }
    }
}

struct Call {
    scope: RunScope,
    caller: LlmCaller,
    asked: String,
    token_hash: [u8; 32],
}

/// Where a finished call is told: the gate (the workspace's spend) and the
/// store (the run's own tally).
#[derive(Clone)]
struct Sink {
    gate: Arc<dyn LlmCallGate>,
    tokens: Arc<dyn RunTokenStore>,
}

impl Sink {
    /// A record that fails is logged, the call already ran. Every forwarded
    /// call ends here once, so it is also where the call is counted for the
    /// refusal alert (`oxy_isolation_proxy_calls_total`).
    async fn record(&self, call: &Call, usage: agentic_core::llm::LlmCallUsage) {
        oxy_telemetry::metrics::record::isolation_proxy_call(!usage.failed);
        if let Err(e) = self.tokens.add_usage(&call.token_hash, &usage).await {
            tracing::warn!(run_id = %call.scope.run_id, error = %e, "isolation agent: run tally not updated");
        }
        if let Err(e) = self.gate.record(&call.caller, &usage).await {
            tracing::warn!(run_id = %call.scope.run_id, error = %e, "isolation agent: usage not recorded");
        }
    }
}

async fn forward(
    state: &ProxyState,
    headers: &HeaderMap,
    query: Option<&str>,
    body: Bytes,
    key: &ApiKey,
) -> Result<reqwest::Response, SendError> {
    let url = match query {
        Some(q) => format!("{}/v1/messages?{q}", state.upstream),
        None => format!("{}/v1/messages", state.upstream),
    };
    let version = headers
        .get("anthropic-version")
        .cloned()
        .unwrap_or(HeaderValue::from_static(DEFAULT_VERSION));
    let mut request = state
        .client
        .post(url)
        .header("x-api-key", key.expose())
        .header("anthropic-version", version)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body);
    if let Some(beta) = allowed_betas(headers) {
        request = request.header("anthropic-beta", beta);
    }
    // The upstream is the operator's fixed provider, so its host's breaker
    // is shared with every other call to it.
    request.send_guarded().await
}

/// The guest's `anthropic-beta` values minus [`SERVER_SIDE_BETAS`], or none.
fn allowed_betas(headers: &HeaderMap) -> Option<String> {
    let kept: Vec<&str> = headers
        .get_all("anthropic-beta")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|b| !b.is_empty() && !SERVER_SIDE_BETAS.iter().any(|s| b.starts_with(s)))
        .collect();
    (!kept.is_empty()).then(|| kept.join(","))
}

fn passthrough_headers(upstream: &reqwest::Response) -> HeaderMap {
    let mut out = HeaderMap::new();
    for name in [header::CONTENT_TYPE, header::CACHE_CONTROL] {
        if let Some(v) = upstream.headers().get(&name) {
            out.insert(name, v.clone());
        }
    }
    out
}

/// A reply read whole (a non-streaming call, or any error from the provider).
async fn whole_back(sink: Sink, call: Call, upstream: reqwest::Response) -> Response {
    let status = upstream.status();
    let headers = passthrough_headers(&upstream);
    let body = match upstream.bytes().await {
        Ok(b) => b,
        Err(_) => {
            sink.record(&call, UsageTap::default().into_usage(&call.asked, true))
                .await;
            return refuse(
                StatusCode::BAD_GATEWAY,
                "the model provider's answer was cut off",
            );
        }
    };
    if !status.is_success() {
        let (kind, message) = provider_error(&body);
        tracing::warn!(
            run_id = %call.scope.run_id,
            status = status.as_u16(),
            kind,
            message,
            "isolation agent: the model provider refused a call"
        );
    }
    let tap = UsageTap::from_body(&body);
    sink.record(&call, tap.into_usage(&call.asked, !status.is_success()))
        .await;
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}

/// The provider's error envelope (`{"error": {"type", "message"}}`), which
/// names what went wrong and never echoes the request. The message is capped.
pub(super) fn provider_error(body: &[u8]) -> (String, String) {
    let error = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").cloned());
    let field = |name: &str| {
        error
            .as_ref()
            .and_then(|e| e.get(name))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .chars()
            .take(200)
            .collect::<String>()
    };
    (field("type"), field("message"))
}

/// A streaming reply: bytes go to the guest as they arrive, the tap reads the
/// counts off them, and the gate is told once, when the stream ends.
fn stream_back(sink: Sink, call: Call, upstream: reqwest::Response) -> Response {
    let status = upstream.status();
    let headers = passthrough_headers(&upstream);
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    agentic_core::hub_task::spawn_with_hub(async move {
        let mut tap = UsageTap::default();
        let mut failed = false;
        let mut chunks = upstream.bytes_stream();
        while let Some(chunk) = chunks.next().await {
            match chunk {
                Ok(bytes) => {
                    tap.feed(&bytes);
                    // The guest went away: stop reading, record what was seen.
                    if tx.send(Ok(bytes)).await.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    failed = true;
                    let _ = tx.send(Err(std::io::Error::other(e.to_string()))).await;
                    break;
                }
            }
        }
        let failed = failed && !tap.saw_usage();
        sink.record(&call, tap.into_usage(&call.asked, failed))
            .await;
    });
    let body = Body::from_stream(futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }));
    let mut response = Response::new(body);
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}
