# Agentic-Core Crate

## Architecture

A generic FSM for LLM-powered problem solving, parameterized by domain.

```
  Intent
    │
    ▼
 Clarifying ──► Specifying ──► Solving ──► Executing ──► Interpreting ──► Done
    ▲               ▲             ▲             ▲               ▲
    └───────────────┴─────────────┴─────────────┴───────────────┘
                        Diagnosing (back-edges)
```

## States and What They Carry

Each variant carries the **input** to the current activity, not the output. The orchestrator holds accumulated outputs as local variables.

| State                        | Carries           | Meaning                                                  |
| ---------------------------- | ----------------- | -------------------------------------------------------- |
| `Clarifying(Intent)`         | Partial intent    | Forming a grounded question from user utterance          |
| `Specifying(Intent)`         | Formed intent     | Grounding intent against semantic model into a spec      |
| `Solving(Spec)`              | Grounded spec     | Producing SQL (skipped when semantic model compiled SQL) |
| `Executing(Solution)`        | Candidate SQL     | Running and validating results                           |
| `Interpreting(Result)`       | Validated results | Producing natural language answer                        |
| `Diagnosing { error, back }` | Error + target    | Routing failure to correct recovery state                |
| `Done(Answer)`               | Final answer      | Terminal                                                 |

## Rules

### Orchestrator owns context, workers receive arguments

The enum is thin. The orchestrator holds prior outputs as local variables and passes what each worker needs:

```rust
let intent = clarify(&raw_input, &catalog).await?;
let spec = specify(&intent, &catalog).await?;
let solution = solve(&spec).await?;
let result = execute(&solution).await?;
let answer = interpret(&intent, &spec, &result).await?;
```

No trait chains. No `HasIntent`. No `HasSpec`. Plain structs, plain arguments.

### LLM does not drive transitions

The orchestrator loop is deterministic. Validators decide success/failure. `Diagnosing` routes back-edges. The LLM is only called as a worker within a state.

```
WRONG:  Ask the LLM "what should we do next?"
RIGHT:  Validator fails → enter Diagnosing → diagnose() → BackTarget
```

### Validators are pure functions

No LLM calls inside validators. They take structured data, return `Result<(), Vec<Error>>`. They are the most important code in the system.

### Tools follow Unix philosophy

Each tool does one thing. 1-2 params in, structured data out. The LLM composes them.

```
WRONG:  resolve_and_validate_metric(name, context, options)
RIGHT:  list_metrics(query) -> Vec<MetricSummary>
RIGHT:  get_metric_definition(name) -> MetricDef
```

Tools per state:

```
clarifying:    list_metrics, list_dimensions, get_metric_definition
specifying:    get_valid_dimensions, get_column_range, get_join_path
solving:       explain_plan, dry_run
interpreting:  render_chart
```

### Semantic model hybrid routing

Decision happens in `Specifying`, not `Clarifying`:

```
Specifying tries catalog.try_compile(&intent):
  Ok(sql)          → spec.source = SemanticLayer, skip Solving
  Err(TooComplex)  → spec.source = LlmWithSemanticContext, enter Solving
```

### Dynamic state skipping

Two kinds:

- Static: `SKIP_STATES` — domain never uses this state
- Dynamic: `should_skip(state, data)` — this query doesn't need this state

For analytics, `Solving` is dynamically skipped when `spec.solution_source == SemanticLayer`.

### Back-edges are path-aware

- `Executing` fails on semantic model path → route to `Specifying` (not `Solving`, it was skipped)
- `Executing` fails on LLM path → route to `Solving`
- `Specifying` can retry itself by switching from semantic model to LLM path

### Retries: don't anchor on previous failures

Carry the error and the spec. Consider NOT carrying the failed SQL. Generate fresh from spec + error. See Olausson et al. 2023 in DESIGN.md references.

### Thinking is read-only

Encrypted blobs preserved WITHIN a tool loop only. Never cross state boundaries. Summaries stream as events for display. Never feed back into the system.

The react runtime deliberately persists provider thinking blocks verbatim in `Turn.native` so they survive resume (spec: `internal-docs/agent-engine-runtime.md`, Layer 2).

### Events: token-level streaming

```rust
CoreEvent::LlmStart    { state, prompt_tokens }   // once per HTTP round
CoreEvent::LlmToken    { token }                   // per output token
CoreEvent::LlmEnd      { state, output_tokens, duration_ms }  // once per HTTP round
CoreEvent::ThinkingStart { state }                 // per thinking block
CoreEvent::ThinkingToken { token }                 // per thinking token
CoreEvent::ThinkingEnd   { state }                 // per thinking block
```

`LlmStart`/`LlmEnd` appear once per HTTP round (i.e. per `provider.stream()`
call). When the tool loop runs N rounds, there will be N pairs, each with
per-round token counts and inference-only timing. `ThinkingStart`/`ThinkingEnd`
pairs may appear multiple times within a single round.

## Domain trait

```rust
trait Domain {
    type Intent;
    type Spec;
    type Solution;
    type Result;
    type Answer;
    type Catalog;
    type Error;
}
```

No trait bounds on associated types. Plain structs.

## The connector contract (`connector`)

`DatabaseConnector` and every type it names, moved here from `agentic-connector`
(domain wave R3) so domains depend on the contract, not on the drivers. This
crate stays a leaf: no Arrow (the Arrow extension stays in `agentic-connector`)
and no workspace crate. `connector/redact.rs` is therefore a **copy** of
`oxy_config::redact`: change the original, then copy it; `agentic-connector`'s
`redact_copy_tests` fails while the two differ. Keep the trait docs' schema
contract (`prepare_schema` reads, `introspect_schema` never answers an empty
schema for a failed read): three source scans in `workspace-runtime` read the
trait from `src/connector.rs` by path.

## The run queue port (`run_queue`)

`RunQueue<Tx>` is how a domain queues a run of its own (a run row plus its
root task) without depending on `agentic-runtime` (domain R2). It is generic
over the caller's transaction so this crate names no database library: the
domain opens the transaction, calls `submit_root`, and commits, so the run, its
task and the domain's own rows land together. The adapter is
`agentic_runtime::run_queue::DurableRunQueue`, for `DatabaseTransaction` only.
Besides `submit_root` it has `resubmit_root` (the root task again, for a run
whose row was reset in place) and `cancel_queued` (stop a run's queued tasks),
both for the preview queue (domain R7). Add a method when a caller needs it; do
not expose `TaskScope` or a parent id until a domain-queued run needs one.

## The run control port (`run_control`)

`RunControl<Db>` is how a domain stops a run of its own: `request_cancel` (the
cross-process cancel request) and `retire` (terminal with a reason, queued tasks
cancelled, in one transaction). Generic over the caller's connection; adapter
`agentic_runtime::run_control::DurableRunControl`. The preview ceiling is its
caller (domain R7).

## The run read port (`run_store`)

`RunStore<Db>` is how a domain reads where a run stands (its `agentic_runs`
`task_status`, `error_message` and `answer`, its root task's `queue_status`,
its events in `seq` order) without depending on `agentic-runtime` (domain R7).
Generic over the caller's connection like `RunQueue<Tx>`, and it returns plain
row types (`RunState`, `QueueState`, `RunEvent`), never entity models. The adapter is
`agentic_runtime::run_store::DurableRunStore`; it rides on
`AgenticState::run_store`, which the pipeline passes to `AgenticState::new`.
`TERMINAL_TASK_STATUSES_SQL` lives here too.

## The react loop (`react`)

The loop driver, dispatch, budgets, nudges, resume, memory across runs and the
run's result store moved here from `agentic-runtime` (domain R7), beside the
`Engine`/`Tool`/`Transcript` traits they drive, so a domain (analytics) names
core, not the runtime. It is pure: no I/O. The stores that do I/O stay in
`agentic_runtime::react`: `DbMemoryStore` (`agent_memory_notes`),
`DbTranscriptStore` (`agentic_run_events`) and the eval's file-backed
`FileMemoryStore`. The runtime re-exports everything here at its old path.
`handle` (`PipelineHandle`) and
`event_registry` (`EventRegistry`, `DomainHandler`) moved the same way from
`agentic_runtime::lifecycle`.

It keeps agentic-core over the 10k code-line cap (about 18.3k `src` lines). A
person accepted that until the Flip (2026-12-02), and at the flip (2026-12-05)
for now: a separate `agentic-react` crate fits no tier (at T0 it would depend on
core, at T1 analytics and the runtime would point sideways at it). Follow-up:
retire `agentic-analytics` and build on `agentic-react`.

## The chat port (`llm::LlmChat`, `llm::LlmClientFactory`)

How a domain talks to a model without naming the LLM clients (domain R7).
`LlmChat<Ev>` is object-safe (used as `Arc<dyn LlmChat<Ev>>`): `run_with_tools`
takes a boxed executor (`ToolExecutor`), plus `complete`, `with_genai_context`
and `build_resume_messages` (provider-shaped, hence a method). A
`LlmClientFactory<Ev>` builds one from a `ClientSpec`. The data a client
carries moved here too (`GenAiContext`, `TraceRedaction`, `AdvisorConfig`,
`DEFAULT_MODEL`, `retry`, `build_continue_messages`,
`inject_additional_properties_false`); `agentic-llm` re-exports each at its
old path. The adapters are `agentic-llm`'s: `LlmClient` implements `LlmChat`,
`ProviderClientFactory` implements the factory, and the tool loop, the
inference spans and `reqwest` stay there. The pipeline passes the factory as a
required value.

## The call gate (`llm::LlmCallGate`)

The one port a model call passes on its way to a provider: `admit` before the
request (a custom app's pause switch and the per-org `pause_llm_calls` kill switch), `record` once after, with
counts and names and never content. `LlmCaller` says whose workspace and what
asked (`AppFunction`, `Surface(name)`, `AgentRun`), and that source decides
where the record lives, so no call is counted twice: `record` writes nothing
for `AgentRun`, whose record is its run events. Neither method has a default,
because one that admitted everything would fail open. Callers:
`agentic_llm::LlmClient` around each provider request of a client given a gate
(`with_call_gate`; every agent run's clients get one from the run's platform,
`ProjectHost::llm_call_gate`, through `agentic_pipeline::run_llm`), and the
functions host for `ctx.llm.complete`. The one
adapter is `oxy-server`'s `PgLlmCallGate`. A budget, a model policy or a rate
limit goes behind this port, not into a caller. Design:
`internal-docs/2026-12-11-document-intake-design.md` §5.7.

## Build and test

```bash
cargo build
cargo test
```
