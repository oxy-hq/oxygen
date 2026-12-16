---
name: oxy-task-spec-default
description: Use when adding or modifying code in `crates/server/src/` (the router, the drivers in `src/drivers/`), a `crates/api-*` surface, or any HTTP handler that involves long-running compute, periodic schedules, multi-step pipelines, or any work that must survive instance death. Triggers include "spawn a background task", "schedule periodically", "run async after returning", "long-running operation", "fire and forget", "tokio::spawn", "background job", "queue this", or PRs that add new work to HTTP handlers. Also triggers when designing features that touch LLM APIs, git clones, embedding builds, or any operation taking >5 seconds.
---

# Default long-running work to TaskSpec on the worker fleet

Per Oxy's scaling design (`internal-docs/multi-instance-fleet.md`, refinement H):

> If a feature has any of {long-running compute, periodic schedule, durability requirement, multi-step pipeline}, it should be a TaskSpec on the worker fleet, not a `tokio::spawn` in an HTTP handler.

## What this means concretely

- New background work **defaults to** enqueueing a `TaskSpec` in `agentic_task_queue` via the existing durable orchestrator: the queue in `crates/infrastructure/airconductor/queue` (`oxy-airconductor`), drained by the worker and coordinator in `crates/infrastructure/airconductor/worker` (`oxy-airconductor-worker`).
- New `tokio::spawn` inside HTTP handlers requires written justification (sub-second fire-and-forget only).
- The worker fleet (`oxy worker`) drains the queue; the HTTP fleet (`oxy serve`) only enqueues.

## When to default to TaskSpec — quick checklist

1. **Does it take more than ~5 seconds?** → TaskSpec.
2. **Does it touch the network, LLM APIs, or external services?** → TaskSpec.
3. **Must it survive `oxy serve` restart?** → TaskSpec.
4. **Will the client poll for status?** → TaskSpec.
5. **Does it run on a schedule?** → TaskSpec.
6. **Could it be retried?** → TaskSpec.

If **any** of these is yes, default to TaskSpec.

## How to add new queued work

1. **Prefer a `custom` kind over a new `TaskSpec` variant.** Enqueue `TaskSpec::Custom { kind, payload }` with a `kind` constant of your own, and register a `TaskExecutor` for it in the host's `CustomTaskRegistry` (a `TaskSeam`, or `crates/server/src/drivers/driver_tasks.rs` when it needs the driver ports). See `internal-docs/agentic-runtime-integration.md` ("One-shot queue work"). Carry only what the executor needs; reference indirect data (e.g., `auth_token_ref` not the raw token).
2. **A new top-level kind is rare and touches four places.** The variant in `TaskSpec` (`crates/agentic/core/src/delegation.rs`), its `TaskKind` in `TaskKind::ALL` and its `source_type` (`crates/agentic/core/src/task_kind.rs`), a stored-form fixture in `task_kind_wire_tests.rs`, and a route in `agentic-pipeline`'s `executor/kinds.rs`. The worker dispatches by kind through a `TaskRegistry`; a kind with no route fails its tasks. Plan for `internal-docs/task-spec-registry.md`: built-in variants are moving onto registered kinds, not growing.
3. **Implement the executor** — invoke the actual work, emit lifecycle events (`Started`, `Progress(_)`, `Done` / `Failed`).
4. **Wire the enqueue site** — replace the `tokio::spawn` with an enqueue of the spec (`crud::enqueue_task`, or the domain's `RunQueue` port).
5. **Status tracking** — domain-specific status columns are updated by the executor as the single writer. Never spawn AND update from the same call site.
6. **Idempotency** — if the same logical work can be enqueued twice (a retry, two replicas, e.g. same repo URL + target path), enqueue it with a dedupe key: `TaskQueue::enqueue_once(db, task, &DedupeKey::for_spec(&spec, &[tenant, ..]))`. The database lets one live task hold the key; a second call gets `Enqueued::Joined` and should roll back its run row. Don't hand-roll a count-then-insert. Semantics: `internal-docs/worker-fleet.md`, "A retried enqueue joins the live task".
7. **Retry policy** — set a `TaskPolicy` with backoff. Don't retry terminal errors (auth expired, permission denied); do retry transient ones (network blip).
8. **Tests** — unit-test the executor happy path + at least one failure mode + idempotency.

## Counter-examples — when `tokio::spawn` is acceptable

- Sub-second fire-and-forget that genuinely doesn't need durability (e.g., emit a metric).
- Per-request streaming aggregation that ends when the SSE connection closes.
- Background work tied to a single SSE stream's lifecycle and reset on reconnect.

In all other cases, prefer TaskSpec.

## Where to look for existing examples

- **Automation execution**: `TaskSpec::Automation` (stored tag `workflow`) — the most mature executor.
- **Airway ELT**: `TaskSpec::Airway` — heavy IO + retries + progress events.
- **Analytics agents**: `TaskSpec::Agent` — LLM-driven multi-step pipeline.
- **Preagg cycles**: `TaskSpec::Custom { kind: "preagg_cycle" }` — periodic refresh, a registered custom kind.

## Refs

- Design doc: `internal-docs/multi-instance-fleet.md` (refinement H)
- Scope survey of current violations: `internal-docs/worker-fleet.md`
- Worker fleet guide: `internal-docs/worker-fleet.md`
- Backend architecture rules: `internal-docs/backend-architecture.md`
