# agentic-runtime

Transport-agnostic execution infrastructure for agentic pipelines. Provides run lifecycle management, event persistence, and streaming — used by both HTTP and CLI.

## Layout

Stage 1 of the airway/airform extraction split the crate into two sub-layers. The second, `orchestrator/` (the "how a run *executes*" half), left in the Airconductor lift (AC1): the durable task queue is `oxy-airconductor`'s (`crates/infrastructure/airconductor/queue`) and the coordinator and worker pool are `oxy-airconductor-worker`'s (`crates/infrastructure/airconductor/worker`). This crate reaches both only through the agentic-core ports, and names the queue as a dev-dependency in tests; it names the worker nowhere.

| Layer | Modules | Purpose |
| -------- | --------- | --------- |
| `lifecycle/` | `state`, `handle`, `event_registry`, `entity/{run,run_event,run_suspension}`, `crud/{runs,events,suspension,queries,task_tree,guarded,boot_cleanup}` | The "what a run *is*" half: run row + event log + suspensions + SSE plumbing. `crud/task_tree` holds the run-record writes the orchestrator makes on a task tree (child rows, merged delegation state, suspend-with-checkpoint, the attempt counter), moved out of `orchestrator/crud` in AC1b. `crud/guarded` and `crud/boot_cleanup` are the run writes guarded by the run's queue tree (they read `agentic_task_queue` in the same statement; `orchestrator_run_columns_test` pins those columns), also moved in AC1b. Zero Airconductor deps. |
| (root) | `migration` | Single SeaORM migrator covering the run tables and the queue tables (`seaql_migrations_orchestrator` tracking table; the queue DDL stays here, AC1). |
| (root) | `agentic_state` | The routes' shared state the host holds (`AgenticState`, with its `ThreadOwnerLookup` port and `ThreadScope`; runtime types only, built by the facade's `agentic_pipeline::state::new_agentic_state` with the domains' event registry). |
| (root) | `project_host` | `ProjectHost`, the host piece of the facade's `ProjectContext` (depth E6): identity, timezone, agent/context reads, secrets, compile dispatch, preview, react flags and the revision rebuild (`rebuilt_at_current_revision -> Option<Arc<Self>>`, which the facade converts into its handle). Its siblings are `ProjectConnectors` (connector), `ModelResolver` (llm) and `MetricWorkspace` (semantic). |
| (root) | `monitor_scan` | The `MonitorScanPort` host port, moved down from `agentic_pipeline::platform` in depth E6 so `oxy-workspace-runtime` names it without the facade. It stays here because it takes a `sea_orm::DatabaseConnection`. `preview_sample` holds `rotates_on_use`. |
| (root) | `run_control` | `DurableRunControl`, the adapter for the kernel `agentic_core::run_control::RunControl` port (domain R7): a domain asks its run to stop (`request_cancel`, the cross-process cancel request) and retires it (`retire`: terminal with a reason, queued tasks cancelled, one transaction), over `crud::{request_cancel, retire_run}`. Built with the host's `RunObservers` (`DurableRunControl::new`, wired by `oxy-server`'s `runtime_host::preview_runs`), and `retire` tells them of each run it retires, so build it with the host's observers, never `RunObservers::none()` outside tests. The connection is the caller's `DatabaseConnection`. The preview ceiling is its caller. |
| (root) | `run_queue` | `DurableRunQueue`, the adapter for the kernel `agentic_core::run_queue::RunQueue` port (domain R2): a domain's run row and root task (`task_id == run_id`, no parent, `TaskScope::Global`) inside the caller's `DatabaseTransaction`; also `resubmit_root` (the root task again, for a run reset in place) and `cancel_queued` (a run's queued tasks), for the preview queue (domain R7). Implemented for a transaction only, never a bare connection. The run row is its own write; the root task and the cancels go through the kernel `TaskQueue<DatabaseTransaction>` port that `DurableRunQueue::new` takes (AC1 prep, as `DurableRunStore` does), so it names no queue code. It holds no database handle; the composition root builds it over the durable task queue (`runtime_host::run_queue`). |
| (root) | `schedules` | The per-workspace `health_eval` / `preagg_cycle` schedule-row reconciles, `create_schedule` and its `ScheduleInput`/`ScheduleError`, and the preagg-cycle seed a promote enqueues — what the compile worker needs, moved down from `agentic_pipeline::scheduler` (which re-exports them) so `oxy-compile-runtime` doesn't depend on the facade. Since depth agentic-4 (A2) also `crud` (the HTTP layer's list/get/update/delete, the workspace cleanup, `next_run_for` and the fire bookkeeping) and `enqueue` (the health-eval and preagg-cycle seeds), re-exported flat here; `agentic_pipeline::scheduler` keeps an old path only for what a crate still names there (depth agentic-4 C1). Only the ticks, `fire_schedule`, `run_schedule_now` and the backfill stay in the pipeline. |
| (root) | `automation_run` | `AutomationRunError` (it wraps a `sea_orm::DbErr`, so it stays here) and `validate_automation_ref`, which wraps the core rule as `AutomationRunError::InvalidInput`. `SOURCE_TYPE` (`"workflow"`) and the ref rule (`check_workflow_ref`) live in `agentic_core::automation_runs` since domain R7 and are re-exported here; `oxy-previews` names the core path. At their old paths, `agentic_automation` re-exports `SOURCE_TYPE` only and `agentic_pipeline::automation_run` re-exports `AutomationRunError` only. |
| re-exported | `airway_request`, `customer_runs`, `preagg_event`, `preview_names`, `preview_sample`, `preview_scope`, `requester`, `step_review`, `workspace_host` | Not this crate's: the runtime vocabulary lives in `agentic_core::…` since domain R1 (types, traits and pure functions a domain names without depending on the runtime), re-exported here at the old `agentic_runtime::<module>` paths. `crud::{customer_run_sql, is_preview_stamped, PREVIEW_STAMP_KEY, RUN_ENVIRONMENT_KEY}` are re-exports of `agentic_core::customer_runs` too. New code names `agentic_core`. |

The legacy flat paths (`agentic_runtime::state`, `agentic_runtime::crud::*`, etc.) are still re-exported at the crate root for back-compat with the external callsites — new external code should prefer the canonical `lifecycle::…` paths so the layering shows up in `use` lists. The worker's and coordinator's (`agentic_runtime::{worker, coordinator}`) are gone: name `oxy_airconductor_worker::{worker, coordinator}`. Inside this crate the canonical paths are mandatory; the flat aliases are external-only.

## Rules

- **Never import domain crates** (analytics, connector, llm). Only depends on `agentic-core` (and the kernel's `oxy-airlayer-compat`); never on `oxy-airconductor` or `oxy-airconductor-worker`, T1 siblings, outside dev-dependencies (rule `airconductor-below-runtime`).
- **Never import HTTP types** (axum). This crate is transport-agnostic.
- Domain-specific behavior is injected via:
  - `serialize_fn: Fn(&Event<Ev>) -> (String, Value)` for bridge task serialization
  - `RowProcessor` closures registered in `EventRegistry` for deserialization
  - `OnResumeFn` callback for domain-specific resume logic
- The next four rules are Airconductor's (`oxy-airconductor-worker` and `oxy-airconductor`), kept here beside the run rows they drive.
- **Owned queue writes are fenced on the claim, not the worker.** `worker_id` is process-stable, so a stale execution and this process's re-claim of the same row look identical to it. `agentic_task_queue.claim_epoch` (bumped by every claim/adopt, never decremented — unlike the `claim_count` retry budget) rides `TaskAssignment.claim_epoch` → `WorkerMessage::Outcome`/`Defer`, and every heartbeat/terminal/defer/release predicate carries it. Cancel tokens and heartbeat tickers are keyed by `(task_id, claim)`. `NO_CLAIM` (0) means unfenced: in-memory transports and virtual root workers. Don't add a task_id-keyed marker to paper over a missing epoch.
- **The worker cap is per process.** `Worker::new` (queue-claimed runs) draws from `process_slots(SlotPool::Queue)` and request-driven drives use `Worker::in_pool(.., SlotPool::Direct)` — each `OXY_WORKER_MAX_INFLIGHT` (default 32) wide, shared by every run in it. Keep request-driven drives out of the queue pool: their `scope_owned` rows can't move to another process. A transport whose receive claims a row must take the slot *before* the claim and hold none while idle (`WorkerTransport::recv_admitted`); a slot is released when the task ends or suspends. Don't give a production worker a pool of its own (`with_max_inflight` is for tests).
- **The coordinator never retries.** A `Failed` outcome that reaches it is terminal. Retries live on the queue row (`TaskPolicy::retry` → `oxy-airconductor`'s `crud/retry.rs`, `transport/durable/retry.rs`), opted into per run by `DurableTransport::retry_failed_root`. Every claim is scoped to a root (`claim_task_under_root`); an unscoped `DurableTransport` reaps, prunes and enqueues but claims nothing.
- The queue NOTIFY carries `task:<task_id>`; a scoped poller wakes only for its own tree (`oxy-airconductor`'s `router/wake.rs`). Anything unattributable must wake everyone — never drop a wake you can't parse.
- The `agentic_runs` table has no domain-specific columns — only `source_type` and `metadata` (JSONB). One accepted exception: the queue-routing columns `concurrency_key` and `concurrency_max`, which the run selection's snapshot and the lease read in SQL, and `app_scope`, reserved for the app hold (#5478) to match in the selections, with `app_function_name` beside it for an operator's function pause (`function_hold`, B2 PR 2c) (`internal-docs/2026-12-21-app-task-groups-design.md` §3). A group is counted under a per-group advisory lock through a partial index on `concurrency_key`, which a `metadata` JSONB path cannot serve. The queue compares a key only for equality and reads `concurrency_max` as a numeric cap; it never interprets what a key names. A domain writes these where it inserts its root run.
- **Finished runs are deleted after `OXY_RUN_RETENTION_DAYS` (90)** by oxy-server's `drivers::run_retention`, child trees and cascades included; a chat thread goes only when all of it is idle. A new table that stores a run id *and reads that run back while its own row is live* (a verdict shown from the run, a settle that joins it) must add a `NOT EXISTS` guard there, or its run disappears under it. A link or record that can dangle needs nothing.
- `PipelineHandle<Ev>` requires `Ev: DomainEvents` — domains provide the concrete type, runtime handles it generically.

## Key Types

```rust
// Transport-agnostic state — used by HTTP server and CLI
pub struct RuntimeState {
    pub notifiers: DashMap<String, Arc<Notify>>,  // wake SSE/CLI subscribers
    pub answer_txs: DashMap<String, Sender<String>>,  // HITL answers
    pub cancel_txs: DashMap<String, watch::Sender<bool>>,  // cancellation
    pub statuses: DashMap<String, RunStatus>,  // in-memory cache
}

// Domain-agnostic pipeline handle
pub struct PipelineHandle<Ev: DomainEvents> {
    pub events: Receiver<Event<Ev>>,
    pub outcomes: Receiver<PipelineOutcome>,
    pub answers: Sender<String>,
    pub cancel: CancellationToken,
    pub join: JoinHandle<()>,
}
```

## Integrating a new system

If you're standing up a new top-level system on top of this runtime
(airform, future ELT/transformation runners — airway is already on the
queue-driven pattern below), follow the walkthrough in
[`internal-docs/agentic-runtime-integration.md`](../../../internal-docs/agentic-runtime-integration.md).
It covers three patterns:

- **Pipeline-style** (analytics) — `DomainSolver` +
  `PipelineHandle`. Lifecycle only; no orchestrator queue.
- **One-shot queue work** (per-workspace health eval) —
  `TaskSpec::Custom { kind }` + a `CustomTaskRegistry` executor registered by
  the host. One durable unit, no FSM, no resume.
- **Queue-driven** (automation and airway; airform still to come) — dedicated
  `TaskSpec` variants drained off the durable task queue; coordinator does the
  fan-out + resume. The worker dispatches each claimed task by its
  `TaskKind` (the stored `type` tag) through a `TaskRegistry`, never by
  matching the variants; an unregistered kind fails the task. **Currently a stub** in that doc — read
  `crates/agentic/automation/` and `crates/agentic/airway/` for now.

The integration doc has the API surface for both layers, the
contributor checklist, and the rules around extension tables and
migrators.

## Testing

- Unit tests: `cargo nextest run -p agentic-runtime`
- Integration tests: `cargo nextest run -p agentic-runtime --test integration -E 'test(run_feed_test)'` (needs Docker; the database comes from `oxy_test_utils::containers::shared_db_url` — never the dev DB). The cases that drive a `Worker` or `Coordinator` (`integration_tests` among them) are `oxy-airconductor-worker`'s: `cargo nextest run -p oxy-airconductor-worker --test integration -E 'test(integration_tests)'`.
