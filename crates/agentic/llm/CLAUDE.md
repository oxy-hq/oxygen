# agentic-llm

Unified LLM provider abstraction with token-level streaming and extended thinking support.

## Providers

| Provider | Type | Config |
| ---------- | ------ | -------- |
| Anthropic | `AnthropicProvider` | API key + model name |
| OpenAI | `OpenAiProvider` | API key + model name + optional base URL |
| OpenAI-compatible | `OpenAiCompatProvider` | API key + model + base URL (Ollama, etc.) |

## Key Types

The contract this crate implements lives in `agentic_core::llm`
(`crates/agentic/core/src/llm/`, domain R4): `LlmProvider`, `StreamRequest`,
`ThinkingConfig` / `ReasoningEffort`, `Chunk`, `ContentBlock`, `Usage`,
`LlmOutput`, `ToolLoopConfig`, `InitialMessages`, `LlmError`, the
`ModelResolver` port, `ResolvedModelInfo` and `LlmVendor`. This crate
re-exports them at the old `agentic_llm::` paths. Its own types are
`LlmClient`, `LlmEngine` and the providers above. A crate that needs only the
contract names `agentic_core::llm` and takes no `agentic-llm`.

```rust
// agentic_core::llm
pub trait LlmProvider: Send + Sync {
    async fn stream(&self, system_prompt, messages, tools, thinking_config)
        -> Result<Stream<Chunk>>;
}

// agentic_llm (this crate)
pub struct LlmClient {
    // Wraps a provider with tool-loop orchestration
    pub async fn run_with_tools(&self, ...) -> Result<LlmOutput>;
}

// agentic_core::llm
pub enum ThinkingConfig {
    Disabled,                      // no thinking asked for: field omitted
    Off,                           // thinking off, explicitly (no-tools calls)
    Adaptive,                      // native 4.6+
    Manual { budget_tokens: u32 }, // native 3.7-4.6
    Effort(ReasoningEffort),       // Low | Medium | High | XHigh(4.7+) | Max
}
```

The variant says what the caller wants; the Anthropic provider converts it to
whatever the target model accepts (`Manual`->`Effort` on 4.7+, `Adaptive`/`Effort`
->`Manual` below 4.6, `xhigh`->`high` below 4.7), warning once per provider. So
pick the variant that expresses intent, not the one the model happens to take.

`Disabled` omits the `thinking` field, and on the Claude 5 models a missing
field means adaptive thinking, paid out of `max_tokens`. The tool-using callers
(tool loop and engine defaults, the analytics solvers, `single_turn`) still send
`Disabled`; whether agents should turn thinking off is an open decision. `Off`
is the explicit switch, sent by the no-tools calls (one-shot, images, the plain
completions in `client/mod.rs`): below 5 (and for an unparseable id) it is the
same body as `Disabled`; Opus 5 / Sonnet 5 / Haiku 5.5 get `{"type": "disabled"}`;
Sonnet 5.5 gets `{"type": "between_tools"}`; Opus 5.5, Fable and Mythos cannot
turn thinking off and get `output_config.effort: "low"`. Table:
`DisabledThinking` in `anthropic.rs`.

## Thinking Support

Extended thinking (reasoning) uses opaque encrypted blobs:

- **Must** be passed back verbatim in subsequent tool-use loops
- **Must NOT** cross FSM state boundaries (discarded on state transition)
- The react runtime deliberately persists provider thinking blocks verbatim in `Turn.native` so they survive resume (spec: `internal-docs/agent-engine-runtime.md`, Layer 2)
- Controlled by `ThinkingConfig` from the agent YAML

## Advisor (Anthropic, react only)

`AnthropicProvider::with_advisor(AdvisorConfig)` declares Anthropic's advisor
tool (beta `advisor-tool-2026-03-01`): a stronger model the executor consults
mid-turn. `advisor.rs` carries the tool JSON and the usage parsing.

- Its `server_tool_use` / `advisor_tool_result` blocks come out as
  `ContentBlock::ServerTool` and **must** go back verbatim, in stream order:
  the react fold keeps stream order for any turn holding one.
- `StopReason::PauseTurn` means the advisor call is still pending. The react
  engine resends with the response appended and no user message. The FSM tool
  loop does not, so only react declares an advisor (`.agentic.yml`
  `llm.advisor`).
- Advisor tokens are only in `usage.iterations`; `Usage.advisor` carries them,
  priced at the advisor model's rates in `TurnUsage.cost_usd`, and reported on
  `LlmEnd.advisor_*`. An advisor model the price table does not know (or an
  empty one) is priced at the dearest Claude rate (`claude-opus-4-1`) with a
  warning, a deliberate break from `pricing.rs`'s "unknown gives `None`": the
  react cost cap must over-count, never read the turn as free.
- The advice of current advisor models is encrypted: replay it, never log it.

## Events

`LlmClient::run_with_tools` emits events through `EventStream`:

- `CoreEvent::LlmStart` / `LlmToken` / `LlmEnd` — per HTTP round (each provider.stream() call)
- `CoreEvent::ThinkingStart` / `ThinkingToken` / `ThinkingEnd` — per thinking block
- `CoreEvent::ToolCall` / `ToolResult` — per tool invocation

## Tracing: one span per HTTP round, two vocabularies

`genai.rs` builds the span around every `provider.stream()` call (the three
call sites in `client/`), and only it records the outcome. The span carries
the product store's `oxy.name = "llm.call"` / `oxy.span_type = "llm"` **and**
the OpenTelemetry GenAI conventions (`otel.name = "chat <model>"`,
`gen_ai.provider.name`, `gen_ai.request.model`, `gen_ai.usage.*`,
`gen_ai.response.finish_reasons`, `server.address`, `error.type`), pinned to
`semantic-conventions-genai@94f432d7126f` — a Development-status spec, so an
upstream rename is a deliberate edit here.

- Prompt/completion content (`gen_ai.input.messages`, `gen_ai.system_instructions`,
  `gen_ai.output.messages`) is recorded, tool-call arguments and tool
  results included, capped at 64 KB per attribute, **except what the caller marks on
  `GenAiContext::redact`** (`genai::TraceRedaction`). A marked text is recorded as its
  marker (a react run's memory notes as `[memory notes omitted: N]`), a named tool's
  arguments as `[omitted]` (`remember` / `forget`), and after `omit_all` (the memory
  merge) no content at all. The model is sent everything. A new recording site
  (an `inference_span` / `observe` caller, an event like the engine's `llm.output`)
  must go through it, or it undoes that privacy rule. The true output size and any
  tool calls past the budget are separate fields (`oxy.gen_ai.output.bytes`,
  `oxy.gen_ai.output.tool_calls_dropped`) — never a marker inside the capped
  attribute, which the cap would cut away. A failed call also records the
  provider's message on `oxy.error.message`.
- Tenant / conversation / agent come from `LlmClient::with_genai_context`;
  the analytics `BuildContext.genai` and the builder client builder set what
  they know. Absent fields are not recorded.
- A provider says who it is through `LlmProvider::provider_name` / `endpoint`
  (defaults: `"custom"`, none); the three real providers map their host to the
  semconv value (`api.openai.com` → `openai`, `*.openai.azure.com` → `azure.ai.openai`).

## The call gate (one way to a provider)

Every `provider.stream()` call in `client/` goes through `LlmClient::gated`
(`client/metering.rs`): the tool loop and plain completions, the round barred
from tool calls, the one-shot request and the request with pictures. With a
gate (`LlmClient::with_call_gate(gate, caller)`, the kernel's
`agentic_core::llm::LlmCallGate`) the request is asked about first, and a
refusal is `LlmError::Refused` with nothing sent; a request that was sent is
recorded once, with the usage of its `Done` or as failed. Without one it is
sent as before. An agent run's clients get one from `ProviderClientFactory::gated`
(`agentic_pipeline::run_llm`); its `Default` builds ungated clients, for tests and
callers with no gate. **A new call site must open its stream through `gated`**, or
it skips the pause and the usage record for every caller; `metering_tests.rs`
has one test per call site. `LlmClient::single_turn` is one provider round
with the caller's tools and no loop, for a surface that forwards a turn (the
world-model voice proxy).

## Image input (one-shot only)

`LlmClient::complete_with_images(&ImageRequest)` sends one user message that
carries pictures and then text, and returns the assistant's text. No tool
loop, no history. Nothing else in the crate changed for it: `LlmProvider`,
the three providers and the tool loop are as they were. Which wire a
provider's pictures travel on (`ImageWire`) is decided from the provider's
type when the client is built; a provider this crate does not know has none
unless the builder names one (`LlmClient::with_image_wire`).

| Provider | Picture on the wire | Bounds (`images/limits.rs`, each with its page) |
| --- | --- | --- |
| Anthropic | `{"type":"image","source":{"type":"base64","media_type","data"}}` | first-party: 100 a request (the page's figure for a 200k-token model; others take 600, and the model's window is not known here), 8000 px a side, 3000 px a side past 20 pictures, 10 MB base64 each, 128 MB a request; any other host: 5 MB each, 20 MB a request |
| OpenAI (Responses) | `{"type":"input_image","image_url":"data:…;base64,…"}` | 1,500 a request, 512 MB a request, 30,000 patches of 32 px a picture |
| OpenAI-compatible (Chat Completions) | `{"type":"image_url","image_url":{"url":"data:…"}}` | OpenAI's; on an Azure host 10 a request and 20 MB each |

- **Never a silent drop.** A provider with no wire, and a provider that
  answers a request that carried pictures with a `4xx`
  that is not auth or a rate limit, both come back as
  `ImageCompletionError::ImagesNotSupported`. The caller decides whether to
  ask again in words.
- **The only bounds are the provider's documented ones.** A request past one
  is not sent (`LimitExceeded`); `ImageLimits::can_carry` is how a caller
  fills one request and starts the next. Nothing downscales: the workspace
  has no image decoder.
- **A picture is never recorded.** The inference span names each picture by
  type, size and label. `ImageRequest::private` also keeps the prompt and the
  answer off the span (timing, usage and error class stay).
- With no pictures it is a plain completion on any provider, so a caller
  that wants a private one-shot uses it for text too.

`agentic-pipeline` exposes it on a prepared one-shot
(`OneShotCompleter::complete_with_images`, `one_shot::images`), which is how a
host crate that may not import this one reaches it.

## PDFs and a schema on a one-shot (`documents`)

`LlmClient::complete_with_attachments(&OneShotAttachmentRequest)` is `complete_one_shot`
(schema, usage with the stop reason, `private`, `ThinkingConfig::Off`, opened through
`gated`) whose user message carries pictures and PDFs (`Attachment`) before the text, in the
order given. `OneShotRequest` is untouched; with no attachments the request is
byte-identical to `complete_one_shot`'s. `OneShotCompleter::complete_with_attachments` is the
facade a host crate uses. It keeps the promises of the image section: never a silent drop
(`AttachmentError::NotSupported(kind)`, from a provider with no wire or a refusal that says so,
read by `images/refusal.rs`), never a byte on the span, nothing of the provider's words in
the error, and only the provider's documented bounds (`LimitExceeded`, nothing sent).

| Provider | PDF on the wire | Bounds (`documents/limits.rs`, each with its page) |
| --- | --- | --- |
| Anthropic | `{"type":"document","source":{"type":"base64","media_type":"application/pdf","data"},"title"?}` | the request size (128 MB; 20 MB on another host); pages (600, 100 under a 1M window) are **not** checked: no PDF parser here, the provider refuses |
| OpenAI (Responses) | `{"type":"input_file","filename","file_data":"data:application/pdf;base64,…"}` | 50 MB a PDF, 50 MB for all |
| OpenAI-compatible (Chat Completions) | none: `NotSupported(Pdf)` | none |

The count bound (`ImageLimits::max_images`) and the request size count pictures and PDFs together.

## Rules

- Infrastructure crate — may be imported by any domain.
- Does NOT depend on runtime, pipeline, or HTTP.
- Provider selection is done in `agentic-pipeline::platform::ProjectContext::resolve_model()`, not here.
