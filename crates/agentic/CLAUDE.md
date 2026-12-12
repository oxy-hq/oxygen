# Agentic Subsystem

## Architecture

Layered design — each layer has strict dependency rules. The rule itself, and how a
call between domains is shaped, is stated once in
[`internal-docs/backend-architecture.md`](../../internal-docs/backend-architecture.md)
("Dependency Direction", "Calls between domains"); this table is the per-crate view.

```
  http (transport)                 pipeline (composition, T2; only oxy-server depends on it)
       │                              │  implements the driver ports, wires the domains
       ▼                              ▼
  ports (driver ports, platform handle) ◄─┤
       │                              ▼
       │                          domains (analytics, automation, airway)
       ▼                              ▼
  runtime, connector, llm, semantic (infrastructure)
       │
       ▼
  core (pure FSM)
```

| Layer | Crates | May depend on | Must NOT depend on |
| ------- | -------- | --------------- | ------------------- |
| **Core** | `agentic-core` | External only (serde, tokio) | Any `agentic-*` crate |
| **Runtime** | `agentic-runtime` | `core`, `oxy-airlayer-compat` (the semantic contract the platform handle names, domain R5) | analytics, workflow, connector, llm, pipeline, http |
| **Infrastructure** | `agentic-connector`, `agentic-llm` | `core`, `oxy-shared` (the bottom platform crate), `oxy-http` (kernel: the one `reqwest` client) | analytics, workflow, runtime, pipeline, http |
| **Domains** | `agentic-analytics`, `agentic-automation`, `agentic-airway` | `core` and the kernel (`oxy-airlayer-compat`, the semantic contract; `oxy-config`, which `agentic-automation` reads its task definition from); `runtime`, `connector`, `llm` only as dev-dependencies (same tier, T1, so the tiers refuse a normal one) | Each other, runtime, connector, llm, ports, pipeline, http |
| **Pipeline** (the composition, T2) | `agentic-pipeline` | All agentic crates but `http` | `http`; and no crate but `oxy-server` may depend on it (tests aside). Takes no `oxy` today |
| **HTTP** | `agentic-http` | `runtime` (the driver ports and the platform handle, since domain R5), `oxy-authn` | pipeline, analytics, automation, airway, connector, llm, core, entity |
| **Surfaces** (the domains' HTTP crates, T2; `oxy-server` mounts them) | `oxy-api-airway` (`airway-api/`), `oxy-api-eval` (`analytics-api/`), `oxy-api-automations` (`automation-api/`) | T0 and T1 by tier: their own domain's core (`agentic-airway`, `agentic-analytics`), `runtime` (the driver ports), infrastructure and the kernel | `pipeline` (as a normal dependency; all three take it as a dev-dependency for their test executors, as the Pipeline row allows), `http`, and any other domain's core (the `[domains]` check). No agentic `[[rules]]` of their own yet: `crate-layers.toml` places them in `agentic_surfaces` only because they live here (phase D wave 3b) |

Core, runtime, infrastructure, the domains and the ports never take `oxy`, the config
adapter (T2): inner tiers take ports from `oxy-config` (or `agentic-runtime`), and
`oxy-server` wires the adapter. The tiers enforce it; there is no separate name rule. The
pipeline and the transport are T2 beside it, so the tiers refuse them `oxy` too.

`agentic-automation` is a sibling domain alongside analytics — no
domain imports another. The cross-domain "subrun" contract
(`SubrunRunner`, `SubrunStep`, `OxyCommentBlock`,
`parse_oxy_comment_block`) lives in `agentic-core::subrun` so any
delegating domain can discover and invoke any executor without taking
a dep on it. `agentic-pipeline` is the only place that wires a
concrete `dyn SubrunRunner` (automation's `OxyAutomationRunner`) into
the analytics solver.

## Crate Responsibilities

| Crate | What it owns | Key types |
| ------- | ------------- | ----------- |
| `core` | FSM framework + cross-domain subrun contract + the runtime vocabulary (`workspace_host`, `step_review`, `requester`, `preview_scope`, `preview_names`, `airway_request`, `preagg_event`, `customer_runs`; domain R1, re-exported at their `agentic_runtime::` paths) + the LLM contract (`llm`: `LlmProvider`, its request/response types, `LlmError`, `ModelResolver`, `ResolvedModelInfo`, `LlmVendor`; domain R4, re-exported at their `agentic_llm::` paths) + the warehouse connector contract (`connector`, domain R3) + the `RunQueue` port a domain queues its own run through (`run_queue`, domain R2; adapter `agentic_runtime::run_queue::DurableRunQueue`) + the react loop (`react`: driver, dispatch, budgets, resume, memory across runs, the result store; its stores that do I/O, `DbMemoryStore`/`FileMemoryStore`/`DbTranscriptStore`, stay in the runtime) and the run's `handle` and `event_registry` (domain R7, all re-exported at their `agentic_runtime::` paths) | `Domain`, `DomainSolver`, `Orchestrator`, `ProblemState`, `CoreEvent`, `UiBlock`, `SubrunRunner`, `SubrunStep`, `OxyCommentBlock`, `connector::DatabaseConnector` |
| `runtime` | [`lifecycle`] (run row, events, suspensions, SSE plumbing — `RuntimeState`; `PipelineHandle` and `EventRegistry` re-exported from core), the run ports' adapters (`DurableRunLedger`, `DurableRunQueue`), the queue reads and the driver ports. The orchestrator left in the Airconductor lift (AC1) for two T1 infrastructure crates, not agentic ones, under `crates/infrastructure/airconductor/`: the durable task queue and its transports (`oxy-airconductor`, `queue/`) and the coordinator and worker pool (`oxy-airconductor-worker`, `worker/`). The runtime meets both through the agentic-core ports. Only the composition names the worker; the composition, the queue consoles and the LISTEN helper's users name the queue. Top-level re-exports keep legacy flat paths working. Also the routes' shared state (`agentic_state::AgenticState`, `ThreadOwnerLookup`). | `agentic_state::AgenticState`, `lifecycle::state::RuntimeState`, `lifecycle::handle::PipelineHandle`, `lifecycle::event_registry::EventRegistry` (the worker's `Coordinator` and `Worker` are `oxy_airconductor_worker::{coordinator, worker}`'s) |
| `pipeline` | The composition (T2, used by `oxy-server` alone): pipeline setup, config resolution, type erasure, the executor dispatch, recovery, the schedule ticks, the event registry, and `PipelineDrivers`, the driver ports' one implementation; builds the routes' shared state | `PipelineBuilder`, `StartedPipeline`, `PipelineDrivers`, `new_agentic_state`, `PlatformAsWorkspace` |
| `ports` | What surfaces name to enter agentic behaviour (depth agentic-4): the driver ports, the platform handle made of the T1 pieces only, and the domain-free run vocabulary | `AgenticDrivers`, `AnalyticsRuns`, `AutomationRuns`, `AirwayRuns`, `ScheduleFire`, `ProjectContext`, `PlatformContext`, `RunPlatformResolver`, `ThinkingMode` |
| `analytics` | Analytics solver, semantic model, extension table | `AnalyticsSolver`, `AnalyticsEvent`, `SchemaCatalog`, `AnalyticsMigrator` |
| `connector` | Database backends behind `agentic_core::connector` | `ConnectorConfig`, `build_connector`, `DuckDbConnector`, `AsArrowConnector` |
| `llm` | LLM providers implementing `agentic_core::llm` (re-exported at the old paths), and the adapters of its chat port: `LlmClient` as `LlmChat`, `ProviderClientFactory` (domain R7) | `LlmClient`, `AnthropicProvider`, `OpenAiProvider`, `LlmEngine`, `ProviderClientFactory`, `client_for_spec` |
| `http` | Axum route handlers, over the driver ports | `router(state, drivers)`, `automation_router`, `airway_router`, `AgenticRoutes`, route handlers (`AgenticState` re-exported from `agentic_runtime`; no re-export of `new_agentic_state`) |
| `automation` | Sibling domain: stateless workflow runner + procedure execution + extension table. Implements `agentic_core::subrun::SubrunRunner` via `OxyAutomationRunner` (alias `OxyProcedureRunner`). | `WorkflowDecider`, `WorkflowRunState`, `commit_decision`, `WorkflowMigrator`, `OxyAutomationRunner`, `WorkflowEventBridge` |

## Migration Strategy

Four independent SeaORM migrators with separate tracking tables:

| Migrator | Tracking table | Location | Owns |
| ---------- | --------------- | ---------- | ------ |
| Central | `seaql_migrations` | `crates/infrastructure/migration/` | Platform + conversation tables |
| Runtime | `seaql_migrations_orchestrator` | `agentic-runtime` | `agentic_runs`, `agentic_run_events`, `agentic_run_suspensions` |
| Workflow | `seaql_migrations_workflow` | `agentic-automation` | `agentic_workflow_state` (incl. prior-cache snapshot columns) |
| Analytics | `seaql_migrations_analytics` | `agentic-analytics` | `analytics_run_extensions` |

Startup order: Central -> Runtime -> Workflow -> Analytics.

## Domain Extension Pattern

Domain-specific run data lives in extension tables, not on the generic `agentic_runs` table:

```
agentic_runs (runtime)          analytics_run_extensions (analytics domain)
├── id (PK)                     ├── run_id (PK, FK → agentic_runs.id)
├── question                    ├── agent_id
├── status                      ├── spec_hint (JSONB)
├── answer                      └── thinking_mode
├── source_type
├── metadata (JSONB)
└── ...
```

New domains add their own extension table with their own migrator. The runtime table stays generic.

## Adding a New Domain

For a quick FSM-style domain that fits the analytics shape:

1. Create `crates/agentic/<domain>/` implementing `DomainSolver` from `core`
2. Add `start_pipeline()` returning `runtime::lifecycle::handle::PipelineHandle`
3. Register event handler via `event_handler()` returning `DomainHandler`
4. (Optional) Add extension table with own migrator
5. Wire into `agentic-pipeline`: add to `PipelineBuilder` + `ErasedHandle` + `build_event_registry()`. If a surface starts it, add the operation to a driver port in `agentic_runtime::drivers` and implement it in `PipelineDrivers`
6. **No changes needed** to `runtime`, `core`, or `http`

For a heavier integration (queue-driven, multi-step, like `agentic-automation` —
the pattern airway/airform will follow), see the full integration reference
in [`internal-docs/agentic-runtime-integration.md`](../../internal-docs/agentic-runtime-integration.md).
That doc covers both patterns (pipeline-style vs queue-driven), the
lifecycle/orchestrator API surface, and a step-by-step checklist.

## Key Rules

- **Runtime is transport-agnostic** — no axum, no HTTP types. Works from HTTP, CLI, gRPC, or tests.
- **Entities are domain-private** — `agentic-http` has zero `entity` crate imports.
- **Cross-domain references are loose** — plain UUID columns, no FK constraints. Application-level cleanup.
- **Events are serialized as `(event_type, payload JSON)`** — the `EventRegistry` handles domain-specific deserialization at read time via registered `RowProcessor` callbacks.
- **Spawn through `agentic_core::hub_task`, never bare `tokio::spawn` / `spawn_blocking`** — `spawn_with_hub`, `spawn_blocking_with_hub`, or `bind_current_hub` on a future handed to a `JoinSet` (`agentic_runtime::hub_task` from `agentic-http`). A bare spawn drops the Sentry hub, and with it the custom-app tag that keeps a tenant's errors out of Sentry; `oxy-guards`' `every_agentic_spawn_carries_a_hub` (`sentry_hub_scan`) fails the build on one. Only a boot-time loop with no request hub to inherit, or a task that outlives the request that started it (a memoized connection's driver), goes in its allowlist.
- **A host crate names runtime vocabulary at its `agentic_runtime` path, not through `agentic-http`.** `AgenticState`, `AutomationRunError` and the run-stream rules (`lifecycle::run_stream::{terminal_event_for_status, poll_after}`) are runtime types; a surface (`oxy-api-*`) that needs only them depends on `agentic-runtime`, a T1 crate, and keeps a sideways or upward `[tier_edges]` line out of `scripts/ci/crate-layers.toml`. A domain outside `crates/agentic/` (`oxy-custom-apps`, `oxy-previews`) does not depend on `agentic-runtime` at all: it names the kernel ports in `agentic-core` (`run_queue::RunQueue` to queue a run, `run_store::RunStore` to read one's state, `run_control::RunControl` to stop one; domain R2/R7), whose adapters the composition root hands in. Entering agentic *behaviour* — starting, resuming or driving a run — goes through a driver port in `agentic_runtime::drivers` (`AgenticDrivers`, a required argument `oxy-server` passes); only `oxy-server` depends on `agentic-pipeline`.
