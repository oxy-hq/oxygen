# Agentic-Core Crate

What every agentic crate agrees on, with no I/O and no other agentic crate below it: the
react loop, the events, the LLM and connector contracts, and the ports a domain queues,
stops and reads its runs through. The engine's design:
`internal-docs/agent-engine-runtime.md`.

## Events are a storage format

`CoreEvent` (`events.rs`) and `AnalyticsEvent` (`analytics_events.rs`) are written to
`agentic_run_events` and read back years later. Many variants (`StateEnter`, `BackEdge`,
`FanOut`, `IntentClarified`, …) are emitted by nothing: they belong to runs from before the
react loop, whose threads still replay. Add variants and optional fields; never rename or
remove one. `agentic-analytics`' `stored_events_tests` holds one stored row per type.

`LlmStart` / `LlmEnd` appear once per provider request, with that request's own token counts
and time. `ThinkingStart` / `ThinkingEnd` pairs may appear several times within one, and every
start has an end. A round's input tokens are `LlmEnd.input_tokens`; old rows have 0 there and an
estimate on `LlmStart.prompt_tokens`.

A provider's thinking blocks are kept verbatim in `Turn.native`, because the provider refuses a
later request that alters them, and so a run can resume after a deploy.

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
`LlmChat` is object-safe: `complete`, one turn of text. A
`LlmClientFactory` builds one from a `ClientSpec`. The data a client
carries moved here too (`GenAiContext`, `TraceRedaction`, `AdvisorConfig`,
`DEFAULT_MODEL`, `retry`,
`inject_additional_properties_false`); `agentic-llm` re-exports each at its
old path. The adapters are `agentic-llm`'s: `LlmClient` implements `LlmChat`,
`ProviderClientFactory` implements the factory, and the inference spans and
`reqwest` stay there. A tool loop is the react loop's, over an `Engine`
(`agentic_llm::LlmEngine`). The pipeline passes the factory as a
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
