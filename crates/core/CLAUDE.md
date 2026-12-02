# `oxy` — the config adapter (`crates/core`)

The published library crate **`oxy`** (path `crates/core`, ~18k lines). Since wave G it is
the **config adapter**: it implements the `oxy-config` ports (`oxy_config::workspace_source`,
in `adapters::workspace::source`) over its loader (`ConfigManager`, `WorkspaceManager`, the
secrets manager, warehouse connectors, the semantic loader), and holds the
workspace-manager extractors (`adapters::workspace::extract`). The config types and the
ports themselves live in `oxy-config`. It is a **library only**: no CLI, no Axum server
(those live in `oxy-server` and the `api-*` surfaces).

## Layering

`oxy` is a T2 crate (depth G6; `scripts/ci/crate-layers.toml`). Only T3 surfaces
(`oxy-api-*`, `oxy-airform`) and `oxy-server` depend on it:

```
oxy-server, api-*, airform  ── may import →  oxy (T2)  ── imports →  oxy-compile, oxy-git,
                                                                     oxy-platform (T1); kernel,
                                                                     oxy-config, oxy-semantic (T0)
```

- **Inner tiers take ports from `oxy-config`, never the `oxy` adapter; adapters are wired
  by `oxy-server` or a surface.** The tiers enforce it: a T0/T1 crate or another T2 crate
  that depends on `oxy` fails the layering check.
- **`oxy` must NOT import any `agentic-*` crate** (Platform → Agentic is banned; see
  `internal-docs/backend-architecture.md`).
- Cross-cutting utilities and error types live in `oxy-shared`; import `oxy_shared`
  directly (the `oxy::shared` re-export is gone). Prefer extending `oxy-shared` over adding another leaf crate.
- Use `OxyError` (`oxy_shared::errors`) + `thiserror`; `tracing` (`info!`/`warn!`/`debug!`),
  never `println!`; CLI-facing strings via the `StyledText` trait from `oxy_shared::theme`
  (re-exported as `oxy::theme`).

## Module map (`src/`, declared in `lib.rs`)

| Module | Owns |
| ------ | ---- |
| `config` (~6.4k) | `ConfigManager` (`resolve_*`, `default_model`, path resolution), scanning and the served revision. The config schema (`model.rs`) is `oxy-config`'s since wave G. |
| `connector` (~6.1k) | Warehouse backends (DuckDB, Snowflake, BigQuery via connectorx, Postgres/MySQL, ClickHouse). Empty-result + result-cap short-circuits live here (see product-context gotchas). |
| `service` (~0.2k) | `secret_manager.rs`, sync. (The task manager, which nothing wrote to, was deleted in domain S7-2; the dead block formatters and `message`, in domain S7.) |
| `adapters` (~1.6k) | The `oxy-config` port implementations (`workspace::source`), the workspace manager and its extractors (`workspace::extract`), secrets and vector-store adapters. |
| `semantic` (~2.5k) | Semantic-model file discovery + `loader.rs` (skips hidden/build dirs — stray copies cause "duplicate view" errors). Compilation itself is `oxy-semantic`/airlayer. |
| `github` (~0.1k) | GitHub API helpers. |
| `database` | DB helpers (`database::client`, a re-export of `oxy_platform::db`). Since domain S7-2 the metric usage types are `oxy_api_observability::metrics::types`, `oxy start`'s containers `oxy_commands::docker`, `is_unique_violation` `oxy_platform::db`, and `workspace_root_path` `oxy_shared::state_dir` (re-exported here). State-dir resolution is `oxy_shared::state_dir` (the `oxy::state_dir` re-export is gone). `theme` (`StyledText`) is `oxy-shared`'s since 2026-11-21, re-exported here; `execution_analytics` (the exec-analytics response types and storage) is `oxy-observability`'s since 2026-11-27; import it from there (the re-export is gone). |

## Key entry points

- `oxy::config::ConfigManager` — resolve project files/paths, read `default_model`, mode detection.
- `oxy::service::secret_manager` — project-scoped secret lookups (must filter by project — tenant isolation invariant).
- The run-output vocabulary (`exec_types`, `exec_runtime`, `types`, `render_stream` / `ClientRenderer`) is `oxy_exec_types`'s (`crates/exec-types`, T1) since domain S7; `oxy` does not name it. Its dead core-observability events (`oxy::observability`) were deleted then.

## Conventions

- Size and complexity limits are `bca.toml`'s (`backend-architecture.md`, "Function & File
  Size"); the connector files are legacy offenders, not a license to add more. New surface →
  new module.
- Warehouse code paths must respect the DuckDB pool's serialized init (concurrent open →
  SIGSEGV) and each connector must short-circuit its empty-result shape.
- Run `cargo check -p oxy` after edits; the `oxy` binary (CLI and server) is `cargo check -p oxy-server`.
