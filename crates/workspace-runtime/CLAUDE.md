# oxy-workspace-runtime

The Oxy-side adapters that plug into the agentic stack. This crate bridges
Oxy's `WorkspaceManager`, `entity` and `oxy::config::*` types into the agentic
port traits declared in `agentic_pipeline::platform` (and the three pieces of
`agentic_automation::WorkspaceContext`: `agentic_connector::ConnectorProvider`,
`agentic_semantic::SemanticWorkspace`, `agentic_runtime::workspace_host::WorkspaceHost`;
automation's blanket impl turns them into a `WorkspaceContext`, so `src/` never
names agentic-automation). `ProjectContext` is four pieces the same way since
depth E6 (`ProjectConnectors`, `ModelResolver`, `MetricWorkspace`,
`ProjectHost`); this crate implements the pieces, stating every method, and
pipeline's blanket impl turns them into a `ProjectContext`. When the platform refactor changes
those types, the churn lands here.

It sits below `oxy-server` and the `api-*` surfaces and above `oxy-app-core`.
It has no routes and no migrator. `src/lib.rs` lists each module and when it
arrived. These rules came from `crates/app/src/agentic_wiring/CLAUDE.md`,
which was deleted with `oxy-app` (decompose DEL, 2026-11-25).

## Wiring at startup

`crates/server/src/router/entry.rs` builds the agentic state once:

```rust
let thread_owner: Arc<dyn ThreadOwnerLookup> =
    Arc::new(OxyThreadOwnerLookup::new(db.clone()));
let state = Arc::new(agentic_http::new_agentic_state(shutdown_token, db, thread_owner));
```

## Wiring per request

`workspace_middleware` (`src/request/workspace_context.rs`, in this crate)
builds the per-workspace adapter and inserts it as an extension. The
background drivers (`crates/server/src/drivers/`) build the same adapter
through `src/driver_ctx.rs`. `crates/server/src/router/middlewares/local_context.rs`
also builds one, but it is the legacy `--local` path: do not design around it.

```rust
let project_ctx = Arc::new(OxyProjectContext::new(workspace_manager.clone(), &host));
let platform: Arc<dyn PlatformContext> = project_ctx.clone();
request.extensions_mut().insert(platform);
```

`host` is the required [`RuntimeHost`](src/runtime_host.rs): the ports this crate
asks through but does not implement. Today that is the compile runtime's lazy
compile (`CompileHost`) and the compile dispatcher factory
(`CompileDispatcherFactory`, which `compile_dispatcher()` resolves per database).
`oxy-server` builds it. An API crate takes the pieces from `AppState`
(`compile_host`, `compile_dispatcher`) and passes them in. This crate never reads
`AppState` for them (depth E3).

HTTP handlers in `agentic-http` extract `Extension<Arc<dyn PlatformContext>>`.
They never see `oxy::*` types.

## Rules

- **Production adapters live here.** This is the only crate that holds both
  `oxy::*` types and implementations of the agentic port traits
  (`ProjectContext`, `WorkspaceContext`, `ThreadOwnerLookup`,
  `MetricTreeRunner`). Do not add adapters in other crates. The one exception
  is the compile worker's: `OxyCompileDispatcher`, its factory and
  `OxyCompiledConfigReader` live in `crates/server/src/compile_dispatcher.rs`
  (depth E3), because they need `oxy-compile-runtime`, which this crate no
  longer depends on. They reach this crate through `RuntimeHost`. A second
  exception (depth E6 4/5): the custom-app function seam's impl,
  `oxy_api_custom_apps::data_plane::function_context::OxyFunctionContext`, a
  newtype over `OxyProjectContext` that delegates to its `pub` methods; its
  Airway seed drives the facade, which this crate is leaving. Other crates may construct `OxyProjectContext`. Test doubles and
  no-op stubs are fine anywhere. An example is the `NoThreadOwner` in
  `oxy-server`'s `route_declarations()`, which builds a router only to read
  its route roles.
- **Keep `WorkspaceManager` out of the `PipelineBuilder` call chain.** Pass
  `Arc<dyn PlatformContext>` instead.
- **Do not query the platform `threads` table ad hoc.** If you need more of
  that kind of access, extend `ThreadOwnerLookup`, or add a similar trait in
  `agentic_pipeline::platform`.
