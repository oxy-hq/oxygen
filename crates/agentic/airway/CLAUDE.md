# agentic-airway

Pattern B subsystem on `agentic-runtime`: queue-driven ELT pipeline
runtime that wraps the external [airway] engine. Sibling of
`agentic-automation` in shape and dependency posture.

[airway]: https://github.com/oxy-hq/airway-internal

## Status

Shipped. The `TaskSpec::Airway` variant, `AirwayEvent` taxonomy, source
and destination factories, the `airway_*` state store/aggregates, and
the real `AirwayWorker` (engine end-to-end, event bridging, load-audit
finalisation) are all in place and exercised by both the HTTP run path
and the queued worker path (`oxy airway run`, which drove it in-process,
was deleted for `oxyc airway run` on 2026-11-21).

## Pipeline

```
TaskSpec::Airway → AirwayWorker.execute() → engine end-to-end → done|failed
```

Single queue row per run. No per-step decisions, no fan-out at the
coordinator. Resource-level fan-out happens inside
`airway::extract_parallel`.

## Aggregates owned

- **WorkspacePipelineState** (`airway_workspace_pipeline_state`) —
  incremental cursor + schema state, keyed by
  `(workspace_id, pipeline_name)`: the same key the lease takes, so a
  run's lease and its cursor can never name different things.
- **PipelineState** (`airway_pipeline_state`) — the legacy row, keyed by
  `pipeline_name` alone. Read once per workspace to adopt, then never
  written again. Retained until every workspace has adopted.
- **LoadAudit** (`airway_load_audit`) — per-extraction audit row,
  keyed by `load_id`, attributed to a workspace.
- **AirwayRunExtension** (`airway_run_extensions`) — per-run metadata
  extending `agentic_runs`.

Migrator: `AirwayMigrator`, tracking table `seaql_migrations_airway`.

## Rules

- Must NOT depend on `oxy`, `oxy-shared`, `entity`, or any other
  platform crate.
- Must NOT depend on `agentic-analytics`,
  `agentic-automation`, `agentic-pipeline`, or `agentic-http`.
- May depend on `agentic-core`, `agentic-runtime`, `agentic-connector`
  (postgres feature, added in stage 3), and the external `airway`
  engine.
- Cross-aggregate refs (`airway_run_extensions.load_id` →
  `airway_load_audit.load_id`) are loose UUIDs — no DB FK to other
  aggregates.
- **`BoxedSourceConnector` must forward every defaulted `SourceConnector`
  method.** Rust does not auto-implement a trait for `Box<dyn Trait>`, so an
  unforwarded method silently resolves to the trait default — accepted,
  compiled, and wrong. It has shipped broken once: `9252a6f56` restored
  `table_name_mappings`, `key_propagation`, `partition_keys`, `sort_keys`,
  `excluded_tables` and `extract_all`. It was also caught pre-merge once, on
  this branch: `32cb6adef` restored 0.1.23's `contracts`, `sandbox_base_url`,
  `contract_for` and `check_contracts` before any of it shipped — that last
  pair would have *inverted* both admission checks, since an empty contract
  map makes `require_declared` refuse the very connectors that declare
  correctly. That it was caught before merge, not after, is evidence the
  check works. `BoxedDestination` carries the same masking class for
  `Destination`'s defaulted methods. When bumping airway, diff the trait's
  method list against `boxed.rs`.
- **Sources are admitted, not just built.** `run_pipeline` calls
  `Source::try_from_connector_with`, never `from_connector` — the latter is
  `-> Self` and so cannot refuse, which is why the policies were dark before
  0.1.23. `environment` is *checked* by admission and *applied* in the source
  factory; both halves are required, since airway resolves sandbox hosts from
  a process-wide global oxy does not install.

- **A source reads with the server's credentials only inside its workspace's
  zone.** `build_source_connector` takes an `AmbientReadScope` (required) and
  refuses a `filesystem` / `ubereats` `base_path` that is local or an
  object-store URL outside `<OXY_SOURCE_UPLOAD_ZONE>/<workspace>` and the
  operator's `OXY_AIRWAY_AMBIENT_READ_PREFIXES` (`ambient_read`; installed by
  `oxy-server` at boot). The worker builds the scope after the executor
  resolved `base_path_var`. Offline builds (previews, schema checks) skip it
  only because `placeholder::offline_source_connector` returns an
  `OfflineSource` with no `extract`; never hand an unadmitted
  `SourceConnector` out. A new kind whose config names a path the engine reads
  ambiently goes in `AMBIENT_PATH_KINDS`.

- **A source reaches only the public internet unless the operator allows the
  host.** `build_source_connector` takes a `SourceAccess` (required; the
  ambient-read scope and an `EgressScope`) and is async: before building, it
  refuses any host the config names that is a non-public IP literal, a plainly
  internal name (`oxy_http::public_only::is_internal_name`), resolves to a
  non-public address (`is_public_ip`), does not resolve, or is a Postgres Unix
  socket, unless `OXY_AIRWAY_EGRESS_ALLOW_HOSTS` (installed by `oxy-server` at
  boot) lists it (`egress`). Hosts are extracted per kind in
  `source_factory_egress.rs`, through the factory's own `Params` structs and
  the engine's own parsers (`tokio_postgres::Config`, `SftpLocation`, the
  NetSuite URL builders); a kind with no arm there is refused at admission, and
  `every_factory_kind_has_an_egress_decision` fails when the factory gains one.
  A new kind gets an arm, an explicit empty list if it names no host. The
  engine enforces the same list again at connect time:
  `deployment_config::install_once` installs airway's egress policy
  (`deployment_global`: `GlobalConfig::egress`, public-only, the list converted
  by `egress::engine_allow_hosts`), which closes DNS rebinding, redirects and
  response-supplied URLs. Keep the two in step: admission must never admit what
  the engine then refuses (`admission_and_the_engine_agree_on_the_same_list`),
  and when bumping airway, re-read `airway::egress`'s roster of what it does not
  reach (`egress.rs`, "What neither closes").

- **One composition, two places to run it.** `compose::run_engine` builds the
  connector, destination, admission, event bridge and pipeline for both the
  in-process `AirwayWorker` and `oxy airway-runner` (`runner`, the sandbox
  design's step 3; dispatched by the worker in an isolated environment where the
  per-org `airway_sandbox` flag is on, `runner::isolated`, step 4). A change to how a run is composed goes
  there, never into one of the two callers. The runner's state store, DSN and
  events are frames its parent answers (`runner::parent::serve`); a new engine
  input the worker supplies needs a `WireCall` (or a `RunSettings` field), and a
  source kind that needs a host port without one is refused in
  `runner/child.rs` (`quickbooks` today). The frame codec mirrors the function
  sandbox's `wire.rs` by hand: keep the header in step.
- **An isolated run never falls back to the worker's process.** With the flag on,
  a claim that fails, a gate that cannot read the workspace, or a QuickBooks
  source fails the run; `runner::isolated` never calls the in-process path. Where
  a run goes is asked through the driven port `ports::IsolatedRunGate`
  (`oxy-server`'s `airway_isolation`), installed at boot with the isolation port
  (`runner::isolated::install`); this crate names no flag vocabulary and no
  backend. A new process-local input the engine reads goes in `RunSettings`
  (`isolated::process_settings`), or the sandboxed run silently lacks it.

## Testing

- Unit tests: `cargo nextest run -p agentic-airway`
- Integration tests need a real Postgres — use testcontainers, never
  the dev DB.
