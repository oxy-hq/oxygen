# oxy-workspace-runtime

The Oxy-side adapters that plug into the agentic stack. This crate bridges a
served workspace, read through the `oxy_config::workspace_source` ports
(`WorkspaceSource`, `WorkingCopySource`; it names no `oxy` type since depth
G5b, and `oxy` is a dev-dependency only), `entity` and the `oxy_config` types
into the agentic port traits, all of which sit below the facade:

- the three pieces of `agentic_automation::WorkspaceContext`
  (`agentic_core::connector::ConnectorProvider`, `agentic_semantic::SemanticWorkspace`
  (`oxy_airlayer_compat::workspace_semantic`'s since domain R5),
  `agentic_core::workspace_host::WorkspaceHost`; depth E7, kernel since R1), which
  automation's blanket impl turns into a `WorkspaceContext`, so `src/` never
  names agentic-automation;
- the four pieces of `agentic_runtime::platform::ProjectContext` (in `agentic-ports`
  from depth agentic-4 A1, in `agentic-runtime` since domain R5; re-exported by
  `agentic_pipeline::platform`) (`ProjectConnectors`, `ModelResolver`,
  `MetricWorkspace`, `ProjectHost`; depth E6 2/5), which the runtime's blanket impl
  (`crates/agentic/runtime/src/platform/project_context.rs`) turns into a `ProjectContext`.
  This crate states every piece method.

`src/` does not depend on `agentic-pipeline` since depth E6 (5/5); only the
tests do. When the platform refactor changes those types, the churn lands
here.

It is a T2 crate, an adapter (domain S3-7, 2026-12-04; T2 is the old T3 since
the domain flip, 2026-12-05; `scripts/ci/crate-layers.toml`): it depends on T0
and T1 crates, and only
`oxy-server` names it. No surface does: each reads it through a port of its
own, implemented in `crates/server/src/surface_contexts/` (a surface's tests
may still take it as a dev-dependency). It sits beside the `api-*` surfaces,
above `oxy-surface-core`:
since depth E11 `src/` names nothing of it (a dev-dependency for the tests
only). The middleware reads its own `WorkspaceRequestState`, which `oxy-server`
builds from `AppState` (`crates/server/src/workspace_request_state.rs`).
It has no routes and no migrator. `src/lib.rs` lists each module and when it
arrived. These rules came from `crates/app/src/agentic_wiring/CLAUDE.md`,
which was deleted with `oxy-app` (decompose DEL, 2026-11-25).

## Wiring at startup

`crates/server/src/router/entry.rs` builds the agentic state once:

```rust
let thread_owner: Arc<dyn ThreadOwnerLookup> =
    Arc::new(OxyThreadOwnerLookup::new(db.clone()));
let state = Arc::new(agentic_pipeline::state::new_agentic_state(shutdown_token, db, thread_owner));
```

`oxy-server` then builds the driver ports over that same state
(`agentic_surface::drivers_for`, i.e. `PipelineDrivers::over(&state)`) and
hands both to `agentic_http::router(state, drivers)` and its siblings.

## Wiring per request

`workspace_middleware` (`src/request/workspace_context.rs`, in this crate)
builds the per-workspace adapter and inserts it as an extension. The
background drivers (`crates/server/src/drivers/`) build the same adapter
through `src/driver_ctx.rs`.

```rust
// The host's opener builds the workspace (depth G5b); `install` puts the
// manager types the extractors read into the request.
let project_ctx = Arc::new(OxyProjectContext::from_opened(&*opened, &host));
opened.install(request.extensions_mut());
// The facade's `Arc<dyn PlatformContext>`, inserted by oxy-server's
// `PipelinePlatformPublisher` (`crates/server/src/platform_publisher.rs`):
publisher.publish(project_ctx.clone(), request.extensions_mut());
```

`publisher` is the required `PlatformPublisher` port, the third field of
`WorkspaceMiddlewareState` (depth E6, 5/5). This crate cannot name the facade's
handle, so the composition root does the coercion; a router that forgets the
port does not compile.

The fourth field is the required `IdeForwarder` (depth E10): the middleware's
fail-safe relay to the ide node when a serve replica has nothing compiled.
`oxy-server`'s `IdeProxyForwarder` implements it over
`oxy_server::ide_proxy` (in `oxy-surface-core` until domain S2-j), which owns the upstream, the loop guard and
the hop.

The request pins (`with_pinned_revision`, `with_staging_pin`,
`current_staging_pin`, `scope_for`) are the kernel's `oxy_shared::pin_scope`,
and the preagg cache reaches the builders as plain values
(`preagg_context::PreaggParts`), not as `oxy-surface-core`'s `PreaggCacheCtx`
(depth E10).

`host` is the required [`RuntimeHost`](src/runtime_host.rs): the ports this crate
asks through but does not implement. Today that is the compile runtime's lazy
compile (`CompileHost`), the compile dispatcher factory
(`CompileDispatcherFactory`, which `compile_dispatcher()` resolves per database),
the metric-monitoring adapters, and since depth E10 the compiled-revision
resolver (`oxy_compile::CompiledRevisions`, which `oxy-surface-core`'s
`compiled_reader` implements and `AppState::compiled_revisions` carries) and
the Airhouse pool's `PoolCeiling` (from `BootConfig`), and since depth G5b the
workspace opener (`oxy_config::workspace_source::WorkspaceOpener`) and the
local-directory DuckDB pool (`agentic_connector::LocalDuckDb`), and since G3 the
model-call gate (`agentic_core::llm::LlmCallGate`) every run's clients pass
(`ProjectHost::llm_call_gate`; `oxy-server`'s `PgLlmCallGate`, and the
`open_llm_gate` harness in tests). It is built
from one [`RuntimeHostParts`](src/runtime_host.rs), every field required.
Every connect takes `connector::ConnectPorts` (the ceiling and the pool) as a
required value; a surface with no host reads the ceiling from
`BootConfig::current().airhouse_pool.ceiling()` and the pool from router state
(`oxy_workspace_request::WithState<E, &'static dyn LocalDuckDb>`, which surfaces alias as `WithLocalDuckDb`; `AppState::local_duckdb`).
`oxy-server` builds it, and implements both new ports
(`crates/server/src/workspace_ports.rs`). An API crate takes the pieces from
`AppState` (`compile_host`, `compile_dispatcher`, `workspace_opener`,
`local_duckdb`) and passes them in. This crate never reads `AppState` for them
(depth E3).

HTTP handlers in `agentic-http` extract `Extension<Arc<dyn PlatformContext>>`.
They never see `oxy::*` types.

## Rules

- **Production adapters live here.** This is the only crate that implements
  the agentic port traits over a served workspace (read through the
  `oxy_config::workspace_source` ports; never add `oxy` back as a normal
  dependency. From depth G6 the tier check refused it (both were T2); from
  S3-7 it could name `oxy`, so the `workspace-runtime-names-no-oxy`
  rule in `scripts/ci/crate-layers.toml` held the line; since S7-5 both are
  adapters (T2 since the flip) and the tiers refuse it again (sideways), with
  the rule kept as the named reason)
  (`ProjectContext`, `WorkspaceContext`, `ThreadOwnerLookup`,
  `MetricTreeRunner`). Do not add adapters in other crates. The one exception
  is the compile worker's: `OxyCompileDispatcher`, its factory and
  `OxyCompiledConfigReader` live in `crates/server/src/compile_dispatcher.rs`
  (depth E3), because they need `oxy-compile-runtime`, which this crate no
  longer depends on. They reach this crate through `RuntimeHost`. A second
  exception (depth E6 4/5 and 5/5): the adapters that name the facade
  (`agentic-pipeline`), which this crate no longer depends on, each built on a
  context this crate makes. They are the custom-app function seam's impl,
  `oxy_server::surface_contexts::custom_apps::OxyFunctionContext`, a
  newtype over `OxyProjectContext` that delegates to its `pub` methods, whose
  Airway seed drives the facade; the two `RunPlatformResolver`s,
  `oxy_api_custom_apps_agent::agent_ask::caller::CallerRunResolver` (over
  `build_caller_context` and `queued_analytics::requester`) and
  `oxy_api_previews::preview_runtime::PreviewRunResolver` (over
  `PreviewPlatformContext`), which `oxy-server`'s `drivers::run_resolver`
  composes; and `oxy-server`'s `PipelinePlatformPublisher`. Other crates may construct `OxyProjectContext`. Test doubles and
  no-op stubs are fine anywhere. An example is the `NoThreadOwner` in
  `oxy-server`'s `route_declarations()`, which builds a router only to read
  its route roles.
- **Keep the workspace ports out of the `PipelineBuilder` call chain.** Pass
  `Arc<dyn PlatformContext>` instead.
- **Do not query the platform `threads` table ad hoc.** If you need more of
  that kind of access, extend `ThreadOwnerLookup`, or add a similar trait in
  `agentic_runtime::agentic_state`, where it lives.
