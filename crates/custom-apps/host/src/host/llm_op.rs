//! `ctx.llm.complete` — one call on the workspace's own model, made by the host.
//!
//! The function sends text and, when it wants structured output, a JSON schema;
//! the platform asks the workspace's own model through the [`FunctionLlm`] port
//! and answers with the text, the parsed JSON when there is some, and the token
//! counts. A `document` or `image` block names a stored PDF or picture
//! (`llm_attachments`). The function never holds a key. Gates, in order: the `llm`
//! capability (the broker's, from the op's registry row: [`CAPABILITY_MISSING`]
//! is its words), the per-invocation call cap, the call gate (today the app's
//! pause switch), the request, then the port. A call that reached the port is
//! then told to the call gate, whether it answered or failed.
//!
//! The call gate is `agentic_core::llm::LlmCallGate`, the one every model
//! caller passes. This host asks and tells it itself, as an app's function
//! (`LlmCallSource::AppFunction`), because it counts a call that never got as
//! far as a provider (no such model, no workspace context) as a failed one.
//! The client its port calls the model with therefore carries no gate, or the
//! call would be counted twice.
//!
//! **Nothing of the prompt or the answer is kept** by this file: the errors
//! below carry a label and, for a provider failure, only its class. The
//! provider's own message may quote the prompt, so it never gets this far.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::OnceCell;

use serde_json::{Map, Value, json};

use agentic_core::llm::{LlmCallGate, LlmCallSource, LlmCaller, LlmRefusal};
use oxy_custom_apps_runtime::env_policy::HostOp;

use super::llm_attachments::{
    AttachmentRef, Claim, MAX_ATTACHMENTS, StoredObjects, lookup_refusal, read_all,
};
use super::llm_usage::usage_of;
use super::{
    FunctionLlm, HostError, LlmAnswer, LlmAttachmentKind, LlmCall, LlmFailure, LlmSession,
    ProjectFunctionHost,
};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// What a function without the `llm` capability sees
/// (`FunctionCapabilities::refuse`).
pub(super) const CAPABILITY_MISSING: &str = "LlmCapabilityMissing: this function has not declared the `llm` capability \
     (add \"llm\": { \"enabled\": true } to its oxy-app.json entry).";

/// `ctx.llm.complete` calls one invocation may make: each spends the org's key.
pub(super) const MAX_LLM_CALLS_PER_INVOCATION: usize = 20;

/// Tokens asked for when the function names none.
const DEFAULT_MAX_TOKENS: u32 = 4096;
/// The most tokens one call may ask for.
const MAX_MAX_TOKENS: u32 = 32_000;
/// `system` and every text block together, in bytes.
const MAX_TEXT_BYTES: usize = 1_048_576;
/// The schema, serialized, in bytes.
const MAX_SCHEMA_BYTES: usize = 65_536;

fn bad(why: impl std::fmt::Display) -> HostError {
    HostError::backend(format!("LlmBadRequest: {why}"))
}

/// A string member of `object`, `None` when absent, an error when it is not a string.
fn string_member(object: &Map<String, Value>, key: &str) -> Result<Option<String>, HostError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(bad(format!("`{key}` must be a string"))),
    }
}

/// What `content` holds: the text of every text block, joined with a blank
/// line between them, and the document and image blocks to read, in order.
struct Blocks {
    text: String,
    attachments: Vec<AttachmentRef>,
}

fn one_block(
    block: &Value,
    texts: &mut Vec<String>,
    refs: &mut Vec<AttachmentRef>,
) -> Result<(), HostError> {
    let block = block
        .as_object()
        .ok_or_else(|| bad("each `content` block must be an object"))?;
    match block.get("type").and_then(Value::as_str) {
        Some("text") => {
            let text = block
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("each text block needs a string `text`"))?;
            texts.push(text.to_string());
        }
        Some("document") => refs.push(AttachmentRef::parse(Claim::Document, block)?),
        Some("image") => refs.push(AttachmentRef::parse(Claim::Image, block)?),
        _ => {
            return Err(bad(
                "each `content` block must have `type` \"text\", \"document\" or \"image\"",
            ));
        }
    }
    Ok(())
}

fn blocks(object: &Map<String, Value>) -> Result<Blocks, HostError> {
    let blocks = object
        .get("content")
        .and_then(Value::as_array)
        .filter(|blocks| !blocks.is_empty())
        .ok_or_else(|| bad("`content` must be a non-empty array of content blocks"))?;
    let (mut texts, mut attachments) = (Vec::with_capacity(blocks.len()), Vec::new());
    for block in blocks {
        one_block(block, &mut texts, &mut attachments)?;
    }
    if attachments.len() > MAX_ATTACHMENTS {
        return Err(bad(format!(
            "{} document and image blocks in one call, past the {MAX_ATTACHMENTS} one call may carry",
            attachments.len()
        )));
    }
    Ok(Blocks {
        text: texts.join("\n\n"),
        attachments,
    })
}

fn max_tokens(object: &Map<String, Value>) -> Result<u32, HostError> {
    let Some(value) = object.get("maxTokens").filter(|v| !v.is_null()) else {
        return Ok(DEFAULT_MAX_TOKENS);
    };
    value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (1..=MAX_MAX_TOKENS).contains(n))
        .ok_or_else(|| {
            bad(format!(
                "`maxTokens` must be an integer from 1 to {MAX_MAX_TOKENS}"
            ))
        })
}

fn schema(object: &Map<String, Value>) -> Result<Option<Value>, HostError> {
    let Some(schema) = object.get("schema").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    if !schema.is_object() {
        return Err(bad("`schema` must be a JSON Schema object"));
    }
    if schema.to_string().len() > MAX_SCHEMA_BYTES {
        return Err(bad(format!("`schema` is over {MAX_SCHEMA_BYTES} bytes")));
    }
    Ok(Some(schema.clone()))
}

/// The request as the function sent it, checked, as a call with no caller name
/// and no attachments yet (the host fills `agent_name`, and reads the objects
/// the returned references name). Every refusal is `LlmBadRequest:`.
pub(super) fn parse(request: &Value) -> Result<(LlmCall, Vec<AttachmentRef>), HostError> {
    let object = request
        .as_object()
        .ok_or_else(|| bad("the request must be an object"))?;
    let Blocks { text, attachments } = blocks(object)?;
    let system = string_member(object, "system")?.unwrap_or_default();
    if system.len() + text.len() > MAX_TEXT_BYTES {
        return Err(bad(format!(
            "`system` and the text blocks together are over {MAX_TEXT_BYTES} bytes"
        )));
    }
    let call = LlmCall {
        model: string_member(object, "model")?,
        system,
        text,
        schema: schema(object)?,
        max_tokens: max_tokens(object)?,
        agent_name: String::new(),
        attachments: Vec::new(),
    };
    Ok((call, attachments))
}

/// `ctx.storage.get`'s reads, for the objects a function names in a block.
#[async_trait::async_trait]
impl StoredObjects for ProjectFunctionHost {
    fn may_read(&self) -> Result<(), HostError> {
        self.caps.refuse(HostOp::StorageGet)
    }

    async fn size(&self, key: &str) -> Result<Option<u64>, HostError> {
        let silo = self.storage_silo(HostOp::StorageGet)?;
        let found = oxy_custom_apps::storage::head(&silo, key)
            .await
            .map_err(lookup_refusal)?;
        Ok(found.map(|object| u64::try_from(object.size).unwrap_or(0)))
    }

    async fn read(&self, key: &str) -> Result<Option<Vec<u8>>, HostError> {
        let silo = self.storage_silo(HostOp::StorageGet)?;
        let found = oxy_custom_apps::storage::get(&silo, key)
            .await
            .map_err(lookup_refusal)?;
        Ok(found.map(|(bytes, _content_type)| bytes))
    }
}

/// The reply the function reads. `json` is there only when a schema was given
/// and the text parses: an answer cut at `maxTokens` does not, and that is the
/// function's to read off `stopReason`, not an error.
pub(super) fn reply(answer: LlmAnswer, schema_given: bool) -> Value {
    let parsed = schema_given
        .then(|| serde_json::from_str::<Value>(&answer.text).ok())
        .flatten();
    let mut out = json!({
        "text": answer.text,
        "model": answer.model,
        "stopReason": answer.stop_reason,
        "usage": {
            "inputTokens": answer.input_tokens,
            "outputTokens": answer.output_tokens,
            "cacheReadTokens": answer.cache_read_tokens,
            "cacheWriteTokens": answer.cache_write_tokens,
        },
    });
    if let (Some(parsed), Some(object)) = (parsed, out.as_object_mut()) {
        object.insert("json".to_string(), parsed);
    }
    out
}

/// A port failure as the function sees it. A provider failure is its class
/// and nothing else: the provider's words may quote the prompt.
pub(super) fn failure(failure: LlmFailure) -> HostError {
    match failure {
        LlmFailure::ModelNotFound(why) => HostError::backend(format!("LlmModelNotFound: {why}")),
        LlmFailure::Unavailable => HostError::backend(UNAVAILABLE),
        LlmFailure::Failed {
            class: EMPTY_RESPONSE,
        } => HostError::backend(format!(
            "LlmFailed: the model call failed ({EMPTY_RESPONSE}): the model used the whole \
             maxTokens budget before writing any text (thinking counts against it); raise maxTokens"
        )),
        LlmFailure::Failed { class } => {
            HostError::backend(format!("LlmFailed: the model call failed ({class})"))
        }
        LlmFailure::AttachmentNotSupported(kind) => HostError::backend(format!(
            "LlmAttachmentNotSupported: the workspace's model does not read {}",
            match kind {
                LlmAttachmentKind::Pdf => "PDFs",
                LlmAttachmentKind::Picture => "pictures",
            }
        )),
        LlmFailure::BadRequest(why) => bad(why),
    }
}

/// The failure class of an answer cut at `max_tokens` before any text: the
/// model spent the budget thinking. `agentic_llm`'s `genai::error_type` word
/// for `LlmError::EmptyResponse`.
const EMPTY_RESPONSE: &str = "empty_response";

/// What a function sees when the platform could not reach the model: the
/// workspace's context would not build. A platform fault, so the label pages.
const UNAVAILABLE: &str = "LlmUnavailable: the model could not be reached just now. Try again.";

/// What one invocation holds between its `ctx.llm.complete` calls.
#[derive(Default)]
pub(super) struct LlmInvocation {
    /// Calls made so far, bounding how many (each spends the org's key) one run makes.
    calls: AtomicUsize,
    /// The port's session, opened by the first call that reaches the port. A
    /// failed open is not kept, so the next call tries again.
    session: OnceCell<Arc<dyn LlmSession>>,
}

/// What a function sees when an admin has paused the app's model calls.
const PAUSED: &str = "LlmPaused: model calls are paused for this app. \
     A platform admin turns them back on in the app's console.";

/// What a function sees when an operator has stopped its org's model calls
/// (the `pause_llm_calls` kill switch).
const SUSPENDED: &str = "LlmSuspended: model calls are suspended for this organization by \
     an Oxygen operator. Try again later.";

/// Everything one call needs beside the request.
pub(super) struct Caller<'a> {
    pub port: &'a dyn FunctionLlm,
    pub gate: &'a dyn LlmCallGate,
    pub db: &'a DatabaseConnection,
    pub agent_name: String,
    /// Who is calling, for the gate: the workspace and the app's function.
    pub caller: LlmCaller,
    pub invocation: &'a LlmInvocation,
    /// The function's storage silo, for `document` and `image` blocks.
    pub storage: &'a dyn StoredObjects,
}

impl Caller<'_> {
    /// Count the call, ask the gate, check the request, ask the port, tell
    /// the gate what happened. The count comes first, so a loop over a bad request
    /// still meets the cap.
    pub(super) async fn complete(self, request: Value) -> Result<Value, HostError> {
        self.within_the_cap()?;
        self.admitted().await?;
        let (mut call, references) = parse(&request)?;
        call.attachments = read_all(self.storage, references).await?;
        call.agent_name = self.agent_name.clone();
        let schema_given = call.schema.is_some();
        let requested = call.model.clone();
        let outcome = self.ask(call).await;
        self.record(requested.as_deref(), &outcome).await;
        outcome
            .map(|answer| reply(answer, schema_given))
            .map_err(failure)
    }

    /// Open the invocation's session if this is the first call to get here,
    /// then ask the model.
    async fn ask(&self, call: LlmCall) -> Result<LlmAnswer, LlmFailure> {
        let session = self
            .invocation
            .session
            .get_or_try_init(|| self.port.open(self.db, self.caller.workspace_id))
            .await?;
        session.complete(call).await
    }

    /// The per-invocation cap.
    fn within_the_cap(&self) -> Result<(), HostError> {
        let n = self.invocation.calls.fetch_add(1, Ordering::Relaxed) + 1;
        if n > MAX_LLM_CALLS_PER_INVOCATION {
            return Err(HostError::backend(format!(
                "LlmCallLimit: this invocation exceeded the \
                 {MAX_LLM_CALLS_PER_INVOCATION}-call limit of ctx.llm.complete"
            )));
        }
        Ok(())
    }

    /// The app this call is made for, for a log line.
    fn app_id(&self) -> Uuid {
        match &self.caller.source {
            LlmCallSource::AppFunction { app_id, .. } => *app_id,
            LlmCallSource::AgentRun | LlmCallSource::Surface(_) => Uuid::nil(),
        }
    }

    /// The call gate. It is a spend control, so only its yes lets the call
    /// through: a gate that could not answer refuses.
    async fn admitted(&self) -> Result<(), HostError> {
        match self.gate.admit(&self.caller).await {
            Ok(()) => Ok(()),
            Err(LlmRefusal::Paused) => Err(HostError::backend(PAUSED)),
            Err(LlmRefusal::Suspended) => Err(HostError::backend(SUSPENDED)),
            Err(LlmRefusal::Unavailable(why)) => {
                tracing::warn!(app_id = %self.app_id(), "llm pause check failed: {why}");
                Err(HostError::backend(
                    "LlmUnavailable: model calls could not be checked just now. Try again.",
                ))
            }
        }
    }

    /// Tell the gate what the call used. A failed write is logged and never
    /// fails the call: the function already paid for the answer.
    async fn record(&self, requested: Option<&str>, outcome: &Result<LlmAnswer, LlmFailure>) {
        let usage = usage_of(requested, outcome);
        if let Err(e) = self.gate.record(&self.caller, &usage).await {
            tracing::warn!(app_id = %self.app_id(), "llm usage not recorded: {e}");
        }
    }
}

impl ProjectFunctionHost {
    /// `ctx.llm.complete(request)`. The capability gate is the broker's; the
    /// workspace is the host's, never the function's.
    pub(super) async fn serve_llm_complete(&self, request: Value) -> Result<Value, HostError> {
        let environment = self.policy.environment().name().to_string();
        let agent_name = format!(
            "app:{}/{}@{environment}",
            self.identity.app_slug, self.identity.function_name
        );
        let gate = self.llm_gates.over(&self.db);
        Caller {
            port: self.llm.as_ref(),
            gate: gate.as_ref(),
            db: &self.db,
            agent_name,
            caller: LlmCaller {
                workspace_id: self.project_id,
                source: LlmCallSource::AppFunction {
                    app_id: self.app_id,
                    function_name: self.identity.function_name.clone(),
                    environment,
                },
            },
            invocation: &self.llm_invocation,
            storage: self,
        }
        .complete(request)
        .await
    }
}

#[cfg(test)]
#[path = "llm_op_tests.rs"]
mod tests;
