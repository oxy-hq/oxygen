# `oxy-config-loader` — the config adapter (`crates/composition/config-loader`)

The library crate **`oxy-config-loader`** (lib `oxy_config_loader`; named `oxy` until 2026-12-05) (path `crates/composition/config-loader`, ~18k lines). Since wave G it is
the **config adapter**: it implements the `oxy-config` ports (`oxy_config::workspace_source`,
in `adapters::workspace::source`) over its loader (`ConfigManager`, `WorkspaceManager`, the
secrets manager, warehouse connectors, the semantic loader), and publishes a workspace
to a request (`adapters::workspace::extract::publish_manager`, the port values the
extractors in `oxy_workspace_request::workspace_manager` read; oxy's own extractors were
deleted in domain S7-5). The config types and the ports themselves live in `oxy-config`. It is a **library only**: no CLI, no Axum server
(those live in `oxy-server` and the `api-*` surfaces).

## Layering

`oxy` is a T2 crate, an adapter (domain S7-5, 2026-12-04; T2 is the old T3 since
the domain flip, 2026-12-05; `scripts/ci/crate-layers.toml`). Only `oxy-server` depends on it normally; a surface's
tests may take it as a dev-dependency:

```
oxy-server  ── may import →  oxy (T2)  ── imports →  oxy-compile, oxy-git, oxy-platform (T1);
                                                     kernel, oxy-config (T0)
```

- **Inner tiers take ports from `oxy-config`, never the `oxy` adapter; only `oxy-server`
  wires it.** The tiers enforce it: any crate but `oxy-server` that depends on `oxy`
  fails the layering check (T0–T1 point up to it, the other T2 crates sideways). A
  surface takes the workspace through `oxy_workspace_request::workspace_manager`.
- **`oxy` names no domain core** (T1, beside the infrastructure it may name). The tiers
  would allow it, so the rule `config-adapter-names-no-domain` refuses it.
- **`oxy` must NOT import any `agentic-*` crate** (Platform → Agentic is banned; see
  `internal-docs/backend-architecture.md`).
- Cross-cutting utilities and error types live in `oxy-shared`; import `oxy_shared`
  directly (the `oxy::shared` re-export is gone). Prefer extending `oxy-shared` over adding another leaf crate.
- Use `OxyError` (`oxy_shared::errors`) + `thiserror`; `tracing` (`info!`/`warn!`/`debug!`),
  never `println!`; CLI-facing strings via the `StyledText` trait from `oxy_shared::theme`
  (re-exported as `oxy_config_loader::theme`).

## Module map (`src/`, declared in `lib.rs`)

| Module | Owns |
| ------ | ---- |
| `config` (~6.4k) | `ConfigManager` (`resolve_*`, `default_model`, path resolution), scanning and the served revision. The config schema (`model.rs`) is `oxy-config`'s since wave G. |
| `connector` (~6.1k) | Warehouse backends (DuckDB, Snowflake, BigQuery via connectorx, Postgres/MySQL, ClickHouse). Empty-result + result-cap short-circuits live here (see product-context gotchas). |
| `adapters` (~1.3k) | The `oxy-config` port implementations (`workspace::source`), the workspace manager and its request publisher (`workspace::extract::publish_manager`) and the vector-store adapters. |
| `semantic` | Only the `inspector::sql_string_literal` re-export a workspace-runtime test names. The sync cache reader (`SemanticManager`) is `oxy_api_workspace_config::semantic_cache` since domain S7-3b(v) (F8 iii); the inspector, loader and render went to api-workspace-config in F8. |
| (gone) | `github`, `database` and `service` were deleted in domain S7-6: the platform pool is `oxy_platform::db::establish_connection`, the secret store `oxy_platform::secrets::{store::SecretsManager, secret_manager}` and the envelope/key-check/master-key helpers `oxy_platform::secrets::*`; a workspace's GitHub token is `oxy_git::github::workspace_token`. Since domain S7-2 the metric usage types are `oxy_api_observability::metrics::types`, `oxy start`'s containers `oxy_commands::docker`, `is_unique_violation` `oxy_platform::db`, and state-dir resolution `oxy_shared::state_dir`. `theme` (`StyledText`) is `oxy-shared`'s, re-exported here; `execution_analytics` is `oxy-observability`'s. |

## Key entry points

- `oxy_config_loader::config::ConfigManager` — resolve project files/paths, read `default_model`, mode detection.
- `oxy_platform::secrets::secret_manager` (not in `oxy` since domain S7-6) — project-scoped secret lookups (must filter by project — tenant isolation invariant).
- The run-output vocabulary (`exec_types`, `exec_runtime`, `types`, `render_stream` / `ClientRenderer`) is `oxy_exec_types`'s (`crates/infrastructure/exec-types`, T1) since domain S7; `oxy` does not name it. Its dead core-observability events (`oxy::observability`) were deleted then.

## Conventions

- Size and complexity limits are `bca.toml`'s (`backend-architecture.md`, "Function & File
  Size"); the connector files are legacy offenders, not a license to add more. New surface →
  new module.
- Warehouse code paths must respect the DuckDB pool's serialized init (concurrent open →
  SIGSEGV) and each connector must short-circuit its empty-result shape.
- Run `cargo check -p oxy-config-loader` after edits; the `oxy` binary (CLI and server) is `cargo check -p oxy-server`.
