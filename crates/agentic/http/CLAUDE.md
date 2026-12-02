# agentic-http

Axum HTTP routes for the agentic pipeline. This is the **transport layer** — thin handlers that map HTTP requests to the driver ports (`agentic_runtime::drivers`) and `agentic-runtime` operations. It does not depend on `agentic-pipeline` (depth agentic-4, B5): `oxy-server` builds the one implementation of the ports and hands it to the routers.

## Routes

| Method | Path | Handler | Description |
| -------- | ------ | --------- | ------------- |
| POST | `/runs` | `create_run` | Start a pipeline (analytics) |
| GET | `/runs/:id/events` | `stream_events` | SSE stream with Last-Event-ID catch-up |
| POST | `/runs/:id/answer` | `answer_run` | Deliver HITL answer to suspended run |
| POST | `/runs/:id/cancel` | `cancel_run` | Cancel running pipeline |
| PATCH | `/runs/:id/thinking_mode` | `update_thinking_mode` | Update thinking mode on completed run |
| GET | `/threads/:thread_id/run` | `get_run_by_thread` | Latest run for a thread |
| GET | `/threads/:thread_id/runs` | `list_runs_by_thread` | All runs for a thread |

## Dependencies

```
agentic-http depends on:
  agentic-runtime   (the driver ports + domain-free run vocabulary — the ONLY domain entry point)
  agentic-runtime   (CRUD/state — domain-agnostic)
  oxy-auth          (AuthenticatedUserExtractor — the only oxy-* import)
```

**Zero `oxy::*` imports.** The host app opens its SeaORM `DatabaseConnection`
once at startup and passes it to `agentic_pipeline::state::new_agentic_state`.
Per-request workspace state arrives as `Extension<Arc<dyn PlatformContext>>`
(`agentic_runtime::platform`) from the app's `workspace_middleware`.

**Zero direct imports of:** pipeline, analytics, automation, airway, connector, llm, core, entity.

## Rules

- **Never import domain crates or `agentic-pipeline`.** A start, resume, retry, drive or
  analytics/automation/airway read goes through a driver port (`agentic_runtime::drivers::AgenticDrivers`).
  Both this crate and the pipeline are T3, so the tier check refuses the edge.
- **The drivers are a required router argument**: `router(state, drivers)`,
  `automation_router(state, drivers)`, `airway_router(state, drivers)`. A handler that needs them
  takes `State<AgenticRoutes>` (`state.rs`), never an `Extension` and never an `Option`, so an
  unwired router does not compile.
- **A start is awaited in the request's future** (`AnalyticsRuns::start` spawns nothing), so a
  dropped request drops the start and its guard fails the run; the stream on it then ends with a
  terminal `error`. Never spawn a start. Port errors come back unchanged and map to the same
  status and terminal event as before. `workspace-runtime`'s `analytics_start_failure_sse` pins
  each pre-loop failure kind.
- **No `oxy::*` imports today.** Host-project state comes via `Extension<Arc<dyn PlatformContext>>`
  (`agentic_runtime::platform`); the DB connection lives on `AgenticState::db`. The tiers would
  permit `oxy` here (this crate is T3, `oxy` T2), but `oxy` is the config adapter, and
  `oxy-server` wires it.
- **Never import `entity` crate.** Thread ownership queries go through `AgenticState::thread_owner` (`ThreadOwnerLookup`).
- `db.rs` is pure re-exports from runtime — no custom logic.
- `sse.rs` is domain-agnostic — `UiEvent`, `squash_deltas`, `is_terminal` only.
- `state.rs` re-exports `AgenticState` (defined in `agentic_runtime::agentic_state`, so
  `oxy-app-core`'s `AppState` can hold it without depending on this crate or the pipeline) and
  defines `AgenticRoutes { state, drivers }`, the routers' axum state.
- `routes/run.rs` starts and resumes through `AnalyticsRuns` (`StartAnalytics`, `ResumeAnalytics`,
  `StartedRun::drive`) — no inline config/solver setup.
- **A caller-supplied `thread_id` is checked before a run starts on it** (`run_scope::ensure_thread_access`):
  404 for a missing thread or one in another workspace, 403 for another user's. The pipeline reads
  the thread's history into the run and appends the run to it, so an unchecked id is a read of
  someone else's conversation and a write into it. Unowned (auto-provisioned) threads stay open to
  the workspace.

## State Management

`AgenticState` (defined in `agentic_runtime::agentic_state`, re-exported here) wraps `RuntimeState`
(via `Deref`) and adds:

- `db` — shared SeaORM `DatabaseConnection` (pool internally), cloned per handler
- `event_registry` — domain event processors for SSE streaming

## SSE Streaming

`stream_events` uses the `EventRegistry` from state to process raw DB rows into frontend events. The registry picks the right domain processor based on the run's `source_type`. No domain event types are imported — the registry handles deserialization internally via registered `RowProcessor` closures.
