# oxy-api-airdynamic (T2)

The adapters and routes for Airdynamic over the `oxy-airdynamic` engine (T1). Design:
`internal-docs/2026-12-04-airdynamic-design.md`. The engine owns the ports; this crate is what sits
behind them. Only `oxy-server` wires it.

## What each adapter sits on

| Piece | Sits on |
| --- | --- |
| `src/control/` | Postgres (Sea-ORM): definitions, registry, run ledger, effects, clock. Platform data, never org data |
| `src/store/` | The workspace's Airhouse (DuckLake), schema `oxy_airdynamic`, behind the `AirhouseSql` seam: `LiveAirhouse` (pgwire, production) and `DuckDbAirhouse` (tests only, `tests/integration/duckdb_airhouse.rs`) |
| `src/semantic.rs` | `SemanticStageReader`: `WorkspaceSemantics` + `MetricTreeRunner::run_query_grouped_checked`, system-mode, promoted revision. Refuses, never drops, a truncated read or ambiguous key |
| `src/module/` | `HostModuleRunner`: runs a world's `world.js` in V8 through the `WorldModuleHost` seam, one isolate per export call under `OXY_AIRDYNAMIC_MODULE_SECS` / `_HEAP_MB` (`BootConfig.airdynamic_module`); `frames` is the wire both ways (fields keep their `view.member` names; the module reads `rows["sales.units"]`). Accepted limits: a null `f64` goes in as `NaN` and answers refuse `NaN`, so a `derive` that passes a null through is refused; an `I64` column with a null or past `i32` goes as `f64` and comes back from `derive` as `F64`; `cx.seed` is its low 53 bits. `ingest` is refused until phase 1b |
| `src/score_task.rs` | `ScoreExecutor` (the `TaskSpec::Custom` executor), `enqueue_score`, and the retry policy. A retryable failure's text starts `airdynamic:retryable`; the pipeline's `retries_failed_root` opts this kind in, or the queue ignores a root task's policy |
| `src/gate_task.rs`, `src/gate_replay.rs` | `GateExecutor`, the `airdynamic_gate` executor a publish queues: it replays the build over `[settled_through − GATE_STEPS, to]` (`derive`, `observe` twice on one session via `HostModuleRunner::observe_twice`, `events`), checks it with `oxy_airdynamic::gate`, and records the report with `builds::record_gate`. A module fault or a `schema_hash` mismatch is a failed gate (the task is done); only `Unavailable` retries (`gate_policy`, which also retries an old worker's `no_custom_executor`). `GatePorts` holds no store, ledger or effect sink: the gate writes no Airhouse row and no watermark |
| `src/builds.rs`, `src/api/` (builds, promote) | A world's module builds: `oxyc airdynamic publish` uploads a build to staging and queues the gate; `promote` moves production and refuses a build the gate has not passed (409 `build_not_served`) or whose `schema_hash` differs from the compiled definition (409 `build_mismatch`, checked first). A gate that stays pending means publish again (the task has no attempt count to turn a last retry into a verdict). The stored gate report names export, error class, row position and step: never a measured value, an entity key or module text (that goes to tracing logs under build and run id) |
| `pilot/store_sales/` | The Customer R pilot's template (a world file, its module and the committed `world.js` bundle) and `bars.json`, the frozen acceptance bars. Placeholders only, no customer data. `oxyc airdynamic report` checks scores against the bars. Runbook: `internal-docs/2026-12-22-airdynamic-store-sales-pilot-runbook.md` |
| `src/record_task.rs` | `RecordExecutor`, the `airdynamic_record` executor, and `record_command`: one queued `RecordCommand` from Oxygen's own producers, recorded into every world at the promoted revision. See "Oxygen's producers" below |
| `src/schedule.rs` | The global tick: reconcile `airdynamic_schedules` with the promoted revision's worlds, fire due rows by compare-and-set so one replica enqueues |
| `src/api/` | Thin routes: worlds, predictions and decisions (record), rescore, scores, coverage, checks. Authz through `role_guards`, never by hand |
| `src/read/` | Read models: SQL text and row mapping for worlds, scores, coverage, checks |

## Oxygen's producers (design Calls 61–64)

Two of Oxygen's own features record forecasts into worlds, when their file sets
`record_forecasts: true`:

| Producer | Built in | Rows |
| --- | --- | --- |
| `anomaly_monitor` | `oxy-metric-monitoring` (`airdynamic_record.rs`), after each scan | Hold-out rows (backfill at once) and forward rows, live past the freshness horizon: the first `ceil(freshness/grain)` start before recording and are backfill. `At::PeriodStart`, `Dist::NormalBand` at 0.95, `timezone: Some(<monitor zone>)`. One command per monitor (split past 1,000 rows): `config_hash` names the monitor, not a segment. A history backfill (`metric_monitor_backfill`, a monitoring task, queued by `POST …/semantic/anomalies/backfill-forecasts`) refits at past origins and sends the same command; every row it records is backfill, as are each scan's hold-out rows, so both land in one `backfill = true` slice. Its run answers the segments recorded, the skipped (segment, origin) pairs by reason, commands and rows, and fails when it builds no command |
| `decision_<name>` | `oxy-api-decision` (`decision/airdynamic_record.rs`), when an `evaluate` or `optimize` run ends `done` in production | The baseline's `outputs.*`. `At::Offset { k }`, `Dist::Quantiles`, `timezone: None` |

How a command gets here:

1. **The producer never calls this crate.** It queues a `TaskSpec::Custom` of kind
   `airdynamic_record` whose payload is `oxy_airdynamic_wire::command::RecordCommand` (T0). Each
   command goes in its own transaction, through `RunQueue::submit_root_once`, keyed on
   `record_digest`. A failed submit is logged; it never fails the scan or the run.
2. **`RecordExecutor` runs it.** For each world at the promoted revision, the engine's pure router,
   `oxy_airdynamic::prediction::route::route_command`, maps rows to targets (`ProducerDef.from`,
   else the same name), entities (`dims` must be exactly `{grain.entity: v}`) and steps.
3. **The one writer records them**, `record_predictions`, as `PredictionSource::Oxygen` (stored
   `"oxygen"`) under `{ app_id: nil, environment: "oxygen" }`.

A skip (no declaring world, a grain mismatch, a filtered series) is an outcome, never a failure.
Only a `RunError` fails the task, and the queue retries it on `airdynamic:retryable` with
`record_policy()`. The end-to-end test is `record_task::monitor_and_decision_commands_score_in_one_world`.

## The dedupe rule (design §10.2)

Appends are not idempotent, so every read dedupes (`src/store/reads/sql.rs`):

1. keep committed runs only: `run_id IN (SELECT run_id FROM oxy_airdynamic.run_commits ...)`;
2. collapse one run's repeats per logical key: `row_number() OVER (PARTITION BY <key>, run_id)`;
3. for a newest read, newest wins: version column, then the run's write time (`written_at`; for the scores winner `scored_at`, the same instant), then `run_id`.

Every final `ORDER BY` ends in the key. Airhouse reads over 1,000 rows need an `ORDER BY`, or paging
drops and repeats rows. DuckLake has no indexes: no `CREATE INDEX`, `PRIMARY KEY`, `UNIQUE`.
A statement is one plain SQL statement: Airhouse reads share a pool, so nothing that outlives a statement (`SET`, temp tables, open transactions).

## Tests

Integration tests are `mod`s of `tests/integration/main.rs`; add a case there, never a new
`tests/*.rs`. Everything but the live suite runs on in-process DuckDB.

The live-tenant suite (`tests/integration/store_live.rs`, `all_store_contracts_on_a_live_tenant`)
is `#[ignore]`d: it runs the whole store contract against a real Airhouse tenant over pgwire.

```bash
set -a; . ./.env; set +a   # AIRHOUSE_BASE_URL, _ADMIN_TOKEN, _WIRE_HOST, _WIRE_PORT, OXY_DATABASE_URL
export OXY_AIRHOUSE_OBS_INSECURE=1                 # a local Airhouse speaks no TLS
export OXY_AIRDYNAMIC_LIVE_WORKSPACE=<workspace id with an Airhouse tenant>
cargo nextest run -p oxy-api-airdynamic --test integration \
  -E 'test(all_store_contracts_on_a_live_tenant)' --run-ignored only --no-capture
```

It leaves rows behind in `oxy_airdynamic` on that tenant (each call has a world of its own), so use
a dev workspace. On a remote box, run it through `scripts/crabbox/cargo.sh`.
