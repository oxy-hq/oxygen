//! `POST /world-model/llm/messages`: one LLM turn for a standalone app.

use axum::Json;
use axum::extract::Extension;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use agentic_core::llm::{
    ClientSpec, GenAiContext, LlmCallGate, LlmCallSource, LlmCaller, LlmError, LlmVendor,
};
use agentic_core::tools::ToolDef;
use agentic_llm::{LlmClient, TurnAnswer, TurnRequest, client_for_spec};
use agentic_runtime::platform::PlatformContext;
use uuid::Uuid;

// ── LLM proxy ────────────────────────────────────────────────────────────────
//
// A thin, single-shot LLM passthrough for standalone apps (the world-model
// voice assistant) that must NOT ship a raw provider key in the browser. The
// client sends an Anthropic-style Messages payload (`system` + `messages` +
// optional `tools`); we resolve the workspace's Anthropic key server-side
// (same secret the analytics pipeline uses), call the provider for ONE turn,
// and return the raw content blocks (`text` + `tool_use`) verbatim. There is no
// tool-execution loop — the client runs the returned actions itself.
//
// The model is pinned server-side and `max_tokens` is clamped: the `X-API-Key`
// is client-visible (it ships in the standalone app), so treat this as an
// untrusted, client-exposed token. There is no per-token rate limiting here —
// the model pin + token clamp only stop callers requesting arbitrary/expensive
// models or oversized completions; they do not throttle volume.
//
// The call goes through the shared client (`agentic_llm::LlmClient`), not a
// provider built here, so it has an inference span and passes the call gate
// (`agentic_core::llm::LlmCallGate`) like every other model call: asked
// before, and counted after in `workspace_llm_usage_daily` under
// [`PROXY_SOURCE`]. A place to bound volume now exists; nothing bounds it yet.

/// Pinned, tool-capable Anthropic model configured for this workspace
/// (`config.yml` → `claude-sonnet-4-6`, `key_var: ANTHROPIC_API_KEY`). The
/// client's `model` field is ignored.
const PROXY_MODEL: &str = "claude-sonnet-4-6";
/// Hard ceiling on `max_tokens` regardless of what the client requests.
const PROXY_MAX_TOKENS_CAP: u32 = 2048;
/// Upper bound on the number of distinct tool name/description strings the
/// interner will ever leak (see [`intern`]). Far above the fixed voice
/// vocabulary (~14 tools); trips only on abuse.
const MAX_INTERNED_STRINGS: usize = 1024;
/// Who the call gate and the inference span are told is calling.
const PROXY_SOURCE: &str = "world_model_proxy";

/// The call gate this route's model calls pass, as the extension
/// `external_routes` layers on.
#[derive(Clone)]
pub(crate) struct ProxyGate(pub Arc<dyn LlmCallGate>);

fn default_max_tokens() -> u32 {
    1024
}

/// Inbound Anthropic-style Messages request. Unknown fields (e.g. the client's
/// `model`) are ignored — the model is pinned server-side.
#[derive(Debug, Deserialize)]
pub struct LlmProxyRequest {
    #[serde(default)]
    system: String,
    /// Provider-native message turns (`{role, content}`). Forwarded verbatim.
    #[serde(default)]
    messages: Vec<Value>,
    /// Anthropic tool definitions (`{name, description, input_schema}`). Empty
    /// for a plain text completion (e.g. the spoken-summary call).
    #[serde(default)]
    tools: Vec<LlmProxyTool>,
    #[serde(default = "default_max_tokens")]
    max_tokens: u32,
}

#[derive(Debug, Deserialize)]
struct LlmProxyTool {
    name: String,
    #[serde(default)]
    description: String,
    input_schema: Value,
}

/// `POST /world-model/llm/messages` — proxy one LLM turn to the provider.
///
/// Auth + workspace/project context come from the external router's
/// middleware; `Extension<Arc<dyn PlatformContext>>` is injected by
/// `workspace_middleware`, so the
/// Anthropic key is resolved per-workspace exactly like the agentic pipeline.
#[tracing::instrument(skip_all)]
pub async fn proxy_llm_messages(
    Extension(ProxyGate(gate)): Extension<ProxyGate>,
    // `Option` (not a bare `Extension`): the platform context is injected by the
    // workspace/local-context middleware only once the workspace config
    // resolves. A workspace with no resolvable config never gets it, so a bare
    // extractor would reject with an opaque 500 — surface a 503 instead.
    platform: Option<Extension<Arc<dyn PlatformContext>>>,
    Json(req): Json<LlmProxyRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Extension(platform) = platform.ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        "workspace context is unavailable".to_string(),
    ))?;

    // Anthropic requires at least one message; reject early with a clear 400
    // rather than forwarding an empty array and surfacing it as a 502.
    if req.messages.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "messages must be non-empty".to_string(),
        ));
    }

    // Resolve the workspace's Anthropic key (honors the cloud secret store, not
    // just a process env var) — same path the analytics runs take.
    let api_key = platform
        .resolve_secret("ANTHROPIC_API_KEY")
        .await
        .filter(|k| !k.is_empty())
        .ok_or((
            StatusCode::SERVICE_UNAVAILABLE,
            "ANTHROPIC_API_KEY is not configured for this workspace".to_string(),
        ))?;

    let workspace_id = agentic_runtime::platform::ProjectContext::workspace_id(platform.as_ref());
    gated_turn(pinned_client(api_key), workspace_id, gate, &req)
        .await
        .map(Json)
}

/// One turn of `req` on `client`, behind `gate`. The handler's only way to a
/// provider: it cannot ask one without naming the gate.
async fn gated_turn(
    client: LlmClient,
    workspace_id: Uuid,
    gate: Arc<dyn LlmCallGate>,
    req: &LlmProxyRequest,
) -> Result<Value, (StatusCode, String)> {
    let tools = tool_defs(&req.tools)?;
    let client = metered(client, workspace_id, gate);
    one_turn(&client, req, &tools).await
}

/// The shared client on the pinned model, with the workspace's key.
fn pinned_client(api_key: String) -> LlmClient {
    client_for_spec(&ClientSpec {
        vendor: LlmVendor::Anthropic,
        api_key,
        model: PROXY_MODEL.to_string(),
        base_url: None,
        azure_deployment_id: None,
        azure_api_version: None,
        headers: None,
        advisor: None,
    })
}

/// `client`, with every request of it behind `gate` as this surface calling
/// for `workspace_id`, and its inference spans naming both.
fn metered(client: LlmClient, workspace_id: Uuid, gate: Arc<dyn LlmCallGate>) -> LlmClient {
    client
        .with_genai_context(GenAiContext {
            agent_name: Some(PROXY_SOURCE.to_string()),
            workspace_id: Some(workspace_id)
                .filter(|id| !id.is_nil())
                .map(|id| id.to_string()),
            ..Default::default()
        })
        .with_call_gate(
            gate,
            LlmCaller {
                workspace_id,
                source: LlmCallSource::Surface(PROXY_SOURCE),
            },
        )
}

/// `ToolDef` requires `'static` name/description; intern each distinct string
/// once (bounded — see `intern`). A full interner (abuse via unique strings)
/// rejects the request rather than leaking unbounded memory.
fn tool_defs(tools: &[LlmProxyTool]) -> Result<Vec<ToolDef>, (StatusCode, String)> {
    let mut defs: Vec<ToolDef> = Vec::with_capacity(tools.len());
    for t in tools {
        let (Some(name), Some(description)) = (intern(&t.name), intern(&t.description)) else {
            return Err((
                StatusCode::BAD_REQUEST,
                "too many distinct tool definitions".to_string(),
            ));
        };
        defs.push(ToolDef {
            name,
            description,
            parameters: t.input_schema.clone(),
            // Don't enforce strict structured-output validation on arbitrary
            // client schemas — Anthropic doesn't need it for tool-use here.
            strict: false,
        });
    }
    Ok(defs)
}

/// One turn on `client`, answered in the Anthropic Messages response shape.
async fn one_turn(
    client: &LlmClient,
    req: &LlmProxyRequest,
    tools: &[ToolDef],
) -> Result<Value, (StatusCode, String)> {
    let answer = client
        .single_turn(&TurnRequest {
            system: &req.system,
            messages: &req.messages,
            tools,
            max_tokens: Some(req.max_tokens.clamp(1, PROXY_MAX_TOKENS_CAP)),
        })
        .await
        .map_err(refusal)?;
    Ok(messages_response(answer))
}

/// What the caller is told when the turn has no answer: the gate's refusal is
/// the platform's (503), anything else the provider's (502).
fn refusal(error: LlmError) -> (StatusCode, String) {
    match error {
        LlmError::Refused(refusal) => (StatusCode::SERVICE_UNAVAILABLE, refusal.to_string()),
        other => (
            StatusCode::BAD_GATEWAY,
            format!("LLM provider error: {other}"),
        ),
    }
}

/// The answer in Anthropic Messages response shape: a single text block (if
/// any) followed by the tool_use blocks. The client reads `content[].type`
/// ("text" → concat, "tool_use" → action), so order within is irrelevant
/// beyond grouping.
fn messages_response(answer: TurnAnswer) -> Value {
    let stop_reason = if answer.tool_calls.is_empty() {
        "end_turn"
    } else {
        "tool_use"
    };
    let mut content: Vec<Value> = Vec::new();
    if !answer.text.is_empty() {
        content.push(json!({ "type": "text", "text": answer.text }));
    }
    content.extend(answer.tool_calls.into_iter().map(|tc| {
        json!({
            "type": "tool_use",
            "id": tc.id,
            "name": tc.name,
            "input": tc.input,
        })
    }));
    let usage = answer.usage.map(|u| {
        json!({
            "input_tokens": u.input_tokens,
            "output_tokens": u.output_tokens,
        })
    });
    json!({
        "content": content,
        "stop_reason": stop_reason,
        "usage": usage,
    })
}

/// Intern a request-supplied string into a `&'static str` for [`ToolDef`],
/// returning `None` once the interner is full.
///
/// The voice client sends a fixed, small set of tool names/descriptions, so the
/// cache leaks each distinct string at most once. The [`MAX_INTERNED_STRINGS`]
/// cap bounds total leakage: a misbehaving client that spams unique strings
/// stops growing memory once the cap is hit (the caller then 400s) instead of
/// leaking unbounded heap.
fn intern(s: &str) -> Option<&'static str> {
    static CACHE: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&existing) = guard.get(s) {
        return Some(existing);
    }
    if guard.len() >= MAX_INTERNED_STRINGS {
        return None;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    guard.insert(s.to_owned(), leaked);
    Some(leaked)
}

#[cfg(test)]
#[path = "llm_proxy_tests.rs"]
pub(crate) mod tests;
