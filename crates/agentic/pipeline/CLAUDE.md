# agentic-pipeline

Starting and driving agentic pipelines. This is the **composition** (T3 since depth agentic-4 C1) — the only crate that knows about all domains, and **only `oxy-server` depends on it** (tests may dev-depend). It holds the executor dispatch, recovery, the schedule ticks, the event registry and `drivers::PipelineDrivers`, the one implementation of the driver ports in `agentic_runtime::drivers`. Surfaces (`agentic-http`, the `oxy-api-*` crates) never import it: they take `AgenticDrivers` as a required argument. The layering rule: `internal-docs/backend-architecture.md`, "Dependency Direction".

## Key Types

```rust
// Callers assemble the platform adapter in their host
// crate (for Oxy: `app::agentic_wiring`) and pass them in.
let project_ctx = Arc::new(OxyProjectContext::new(workspace_manager, &host));
let platform: Arc<dyn PlatformContext> = project_ctx.clone();

// Fluent builder for pipeline setup
PipelineBuilder::new(platform.clone())
    .analytics("agent_id")
    .question("What is revenue?")
    .thread(thread_uuid)
    .thinking_mode(ThinkingMode::Auto)
    .start(&db).await?                // → StartedPipeline

// Type-erased handle — hides domain event type
started_pipeline.drive(db, state, answer_rx, cancel_rx).await;
```

## What This Crate Provides

| Function | What it does |
| ---------- | ------------- |
| `PipelineBuilder::start()` | Config loading + connector resolution + solver building + DB insert + pipeline startup |
| `StartedPipeline::drive()` | Type-erased `drive_pipeline()` call — works for any domain |
| `build_event_registry()` | Creates `EventRegistry` with all domains pre-registered |
| `insert_run()` | Runtime run insert + analytics extension insert |
| `update_run_done()` | Runtime update + analytics spec_hint extension |
| `update_run_thinking_mode()` | Analytics extension update |
| `get_thread_history()` | Runtime query + analytics extension join |
| `get_analytics_extension[s]()` | Extension table queries |
| `run_agentic_eval()` | Headless pipeline execution for eval/testing |
| `drivers::PipelineDrivers` | The one implementation of the driver ports in `agentic_runtime::drivers` (`AnalyticsRuns`, `AutomationRuns`, `AirwayRuns`, `ScheduleFire`; depth agentic-4 B1). Each method delegates to the function in this table, unchanged; `oxy-server` builds it from its `AgenticState` (`agentic_surface`) and hands it to the surfaces as a required argument. A new operation a surface needs goes on a port **and** here |
| `queued_run::attempt()` | A queued analytics run's claim-safe start (admission, the execution stamp, the heartbeat, `Settled`): its pipeline starts at most once. Every executor of a queued run (the custom-app ask, the chat run) goes through it |
| `bi_queries` | The adapters behind automation's BI ports (`agentic_automation::ports`): `OmniApiQueries` over `omni`, `LookerApiQueries` over `oxy-looker`, each building its client per call. `step_ports()` is what every step runner here hands `run_automation_step` (domain phase, wave D), with the rollup reads below |
| `rollup_reads` | The adapters behind the two domains' rollup ports over `agentic_connector::rollup`: analytics' `RollupReader` (`DuckDbRollupReader`; `rollups()` pairs it with the platform's `PreaggContext` for every analytics run started here) and automation's `RollupReads` (`DuckDbRollupReads`, in `step_ports()`). Each read runs on a blocking thread with the caller's hub (domain R6) |
| `platform::resolve_connectors()` | Resolve database names → `ConnectorConfig` via `ProjectContext` |
| `run_llm` | Every model client a run builds (the analytics factory, the react engine's, the memory merge's, the headless answer's), behind the platform's call gate (`ProjectContext::llm_call_gate`) as `LlmCallSource::AgentRun`, so the org's `pause_llm_calls` reaches runs. A new client for a run comes from here, never `client_for_spec` directly |

## Config Path Resolution

`agent_definition::read_analytics_agent` (used by `load_analytics_agent`,
`resume_analytics` and the headless eval) refuses an `agent_id` that is not a
relative path inside the workspace (absolute, `..`, empty), since it comes from
HTTP bodies and queued runs. It then asks the host (`resolve_agent`). Reading a compiled
revision, the host answers for good — the row, `Missing` (404) or `Unavailable`
(503), never the disk. On a working-copy host (`Origin::Disk`: an IDE draft branch,
single-process mode) the host's own answer reads the working copy, by the listing
and then by each candidate path (so `.agentic.yaml`, `.test.` names and skipped
directories still load). Only a host that answers `Ok(None)` (CLI, tests) leaves
the pipeline to read the working copy itself
with extension fallback:

1. Try literal path: `base_dir/agent_id`
2. If not found, try: `base_dir/agent_id.agentic.yml`
3. If neither exists, return the original path (produces a clear error)

A path that exists but resolves outside `base_dir` once symlinks are followed is
refused too. `oxyc agentic run` (over `POST /analytics/runs`) takes only the
relative name; the Rust `oxy agentic run`, which turned an absolute path inside
the workspace into it, became a stub on 2026-11-24 and was deleted 2026-11-26.

## Platform Boundary

This crate has **zero `oxy::*` dependencies**. All access to host-project
state goes through three traits declared in [`platform`]:

| Trait | Purpose |
| ------- | --------- |
| `platform::ProjectContext` | `resolve_connector`, `resolve_model`, `resolve_secret`, … Since depth E6 it is four pieces, each in the crate that owns its types: `agentic_core::connector::ProjectConnectors`, `agentic_core::llm::ModelResolver`, `oxy_airlayer_compat::workspace_semantic::MetricWorkspace`, `agentic_runtime::project_host::ProjectHost`. A host implements the pieces and gets `ProjectContext` from the forwarding blanket impl, in `agentic-runtime` (`crates/agentic/runtime/src/platform/project_context.rs`) since domain R5 and re-exported here (`project_forwarding_tests`, still in this crate, checks every method is forwarded); a test fake implements `ProjectContext` directly. A new method goes on the piece that owns its types **and** gets a forwarder |
| `platform::ThreadOwnerLookup` | `thread_owner(thread_id)` — used by HTTP for auth. Defined in `agentic_runtime::agentic_state` beside `AgenticState`, which holds it; re-exported here |
| `platform::PlatformContext` | `agentic_runtime::platform::PlatformContext`, re-exported: `ProjectContext` plus the three workspace pieces (`ConnectorProvider`, `SemanticWorkspace`, `WorkspaceHost`). Automation's `WorkspaceContext` is **not** a supertrait since depth agentic-4 A1, so `dyn PlatformContext` does not upcast to it: pass `workspace_of(&platform)` (an `Arc<dyn WorkspaceContext>`) or `&PlatformAsWorkspace(&*platform)` (a `&dyn WorkspaceContext`). `PlatformAsWorkspace` forwards every piece method (`as_workspace_tests`). |

Adapters live in the host. For Oxy they live in
[`oxy-workspace-runtime`](../../composition/workspace-runtime/) — `OxyProjectContext`
implements `PlatformContext`, `OxyThreadOwnerLookup` implements
`ThreadOwnerLookup`.
Platform-refactor work happens there, not here.

When adding a new platform touchpoint, add a method to the relevant port
trait in this crate and an impl in the host adapter, rather than adding `oxy`
as a dependency. This crate takes no `oxy` today; the tiers would permit it
(this crate is T3, `oxy` T2), but `oxy` is the config adapter, and `oxy-server`
wires adapters (`internal-docs/backend-architecture.md`, the onion line).

## Rules

- This crate MAY import all agentic crates — it's the composition layer.
- **`src/` imports no platform crate** besides `entity` and `oxy-http` (the
  outbound HTTP client, a kernel crate below everything, so every crate may
  depend on it: `internal-docs/backend-architecture.md`); no `oxy` today, which
  the tiers would permit here (T3) but the port design does not need. It **does** depend on `entity` (a real `Cargo.toml`
  dependency) — imported with `use entity::` in exactly two files,
  `airway_config.rs` (`entity::airway_source_config`) and `backfill.rs`
  (`entity::backfill_checkpoints`, `entity::backfill_ranges`). The stage-2
  airway admission resolver (`airway_config::resolve_admission`) lives here
  specifically because this crate, unlike `agentic-airway`, is allowed to
  depend on it. It stays the **only** merge implementation: the automation
  domain reaches it through `airway_config::PipelineAirwayAdmissionResolver`,
  this crate's impl of the `agentic_automation::AirwayAdmissionResolver` port.
  Do not move the merge into `agentic-airway` to "share" it — that crate is
  barred from `entity`, and `agentic-automation` importing it would be a
  domain→domain edge. The returned type (`ResolvedAdmission`) lives in
  `agentic-core`, beside the `TaskSpec::Airway` fields it fills, so every
  layer can name the shape without taking a DB dependency.
  `recovery.rs`, `retry.rs`, `scheduler.rs`, and `executor/mod.rs` also
  reference something spelled `entity::`, but it's `agentic_runtime::entity`
  — a same-named, unrelated module local to `agentic-runtime`
  (`crates/agentic/runtime/src/lib.rs:52`), which has no `entity` crate
  dependency at all. Don't conflate the two when auditing this crate's
  `entity` usage — check the qualified path, not the substring.
  This prohibition governs `src/` only. Test binaries here **do** run the
  central migrator — `airway_source_config` is a central-migrator table, not an
  agentic-owned one — but they reach it through
  `oxy_test_utils::migration::migrate_shared_test_db`, which hard-codes central
  and takes the runtime and domain migrators as type parameters. No test names
  the `migration` crate, so it is not in `[dev-dependencies]`; it still arrives
  transitively (with `oxy-shared` behind it) for test binaries only, and never
  touches `src/`. The helper is generic precisely so that `oxy-test-utils`, a
  platform crate that `oxy` and `oxy-server` also dev-depend on, needs no
  `agentic-*` dependency of its own.
- Only `oxy-server` imports `agentic-pipeline`; a surface names a driver port in `agentic_runtime::drivers` (the tier check refuses a T3 → T3 edge).
- Re-exports the domain types `oxy-server` needs (the `pub use` block in `src/lib.rs`: `AnalyticsRunMeta`, `AnalyticsMigrator`, `AnalyticsMetricSink`, `SharedMetricSink`, the automation migrator). `ThinkingMode` is the kernel's (`agentic_core::thinking_mode`, re-exported by the runtime).
- **Old-path re-exports of what moved to `agentic-ports` (depth agentic-4 A1–B1), and on to `agentic-runtime` when that crate dissolved (domain R5),** stay only where a crate in the workspace still names them (mostly this crate's and the surfaces' integration tests, and `oxy-server`). Name a moved item at its `agentic_runtime` path in new code.

## Testing

- Integration tests: `OXY_DATABASE_URL=... cargo nextest run -p agentic-pipeline --test integration -E 'test(integration_tests)'` (8 tests)
- The workflow-recovery test provides its own `FakePlatform` impl of `PlatformContext` rather than constructing a real `WorkspaceManager` — the test deliberately exercises only the DB-driven executor arm.
