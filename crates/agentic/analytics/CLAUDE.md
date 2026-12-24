# agentic-analytics

The analytics domain: the agent's config (`.agentic.yml`), its semantic catalog, the tools
of the react loop that turn a question into queries and an answer, and the events and run
metadata it stores. How a run works: `internal-docs/agent-engine-runtime.md`.

## Extension Table

Domain-specific run data in `analytics_run_extensions`:

| Column | Type | Purpose |
| -------- | ------ | --------- |
| `run_id` | TEXT PK | FK to `agentic_runs.id` |
| `agent_id` | TEXT | Which `.agentic.yml` config was used |
| `spec_hint` | JSONB | Prior query structure for cross-turn continuity |
| `thinking_mode` | TEXT | `"auto"` or `"extended_thinking"` |

Migrator: `AnalyticsMigrator` with tracking table `seaql_migrations_analytics`.

## Key Exports

- `react::*` — the toolset, prompt and citations of a run (below)
- `AnalyticsEvent` — the events a run stores. Most variants are emitted by nothing today: runs
  from before the react loop hold them, and opening an old thread replays them. **Never remove
  or rename one**; `stored_events_tests` fails if a stored row stops reading
- `start_brief_pipeline(BriefParams)` — a brief agent (`instructions:` alone): one model call,
  no loop
- `event_handler()` → `DomainHandler` for EventRegistry registration
- `AgentConfig` / `BuildContext` — config loading
- `SchemaCatalog` / `SemanticCatalog` — data catalog implementations
- `extension::AnalyticsMigrator` — extension table migrations
- `extension::crud::*` — extension table CRUD

## `react` module

`src/react/` is the analytics toolset for the react loop (`agentic_core::react`): `search` and
`read` over the agent's `context:` file snapshot, `query` (raw SQL or semantic) behind a
read-only gate, the system prompt, answer citations and table rendering. The loop is in
`agentic-core` (its two Postgres stores stay in `agentic-runtime`); `agentic-pipeline::react_run` assembles a run. See
`internal-docs/agent-engine-runtime.md`.

- **Leak boundary.** `search` and `read` reach only the files the agent's `context:`
  globs resolve (view, topic, `.sql`, `.md`; no `.test.` names, no `..` or symlink
  escapes), loaded once into `WorkspaceFiles`. That keeps eval gold SQL and notes out of
  the agent's reach; never add a tool that reads the workspace outside the snapshot.
- **The metric-tree and anomaly tools are the one exception, and return no file text.**
  `tools::MetricTreeTool` (`explain_metric`, `find_opportunities`, `metric_sensitivity`,
  `predict_impact`) runs the executor (`crate::exec`) over the host's `MetricTreeRunner`, which loads the whole compiled semantic model and runs SQL airlayer
  generates. Only the op's numbers come back. They are offered only with a runner
  (`ReactAnalytics::with_metric_tree`).
  `tools::AnomalyTool` (`list_anomalies`, `detect_anomalies`, `explain_anomaly`) does the
  same (`crate::exec` again) over the host's `AnomalyStore` and that runner: it reads anomaly rows (numbers and
  member ids, scoped to the platform's workspace) and writes only to that store. It is
  offered only with both ports (`ReactAnalytics::with_anomalies`), because the
  executor needs both. Both port traits are defined in `oxy-airlayer-compat` (re-exported
  here at `metric_tree_runner` / `anomaly_store`), so `oxy-metric-monitoring` implements
  and drives them without depending on this crate.
- **Layering.** Analytics knowledge stays here. `agentic-runtime` must not learn
  anything about analytics: a tool talks to the loop only through `ToolReply` and opaque
  `Artifact { event_type, payload }` rows, and never through an analytics type.
- **The read-only gate fails closed; it is not the guarantee.** `query` runs nothing
  that `read_only::gate` has not accepted as one read statement. A parse error is a
  refusal, never a fallback. The gate is the fast refusal with a hint. The guarantee is
  the connector's `execute_query_read_only` (a read-only Postgres transaction with a
  role check, a locked DuckDB), which `query` calls and nothing else; it must hold with
  the gate deleted. Never route `query` through `execute_query`. A gate relaxation
  still needs a test that the fake connector never received the write.
- **A rollup read is the one query that skips the connector.** `tools::rollup` answers
  a covered `semantic` query from a live pre-aggregation's Parquet in an in-memory
  DuckDB, through the `preagg_exec::RollupReader` port that a run's `Rollups` carries
  (the adapter is `agentic_pipeline::rollup_reads` over
  `agentic_connector::rollup`, domain R6; this crate never names the engine). It is safe because the SQL
  is Oxy's (`generate_reagg_sql`), wrapped as `SELECT * FROM (…) LIMIT n`, and reads
  only files the rebuild wrote. A raw `sql` or `verified` query must never reach it.
  The `is_preagg` flag on the row names the tier that answered, so a fallback to the
  warehouse reports `false`.
- **Metric usage is recorded only where a host attaches a sink.**
  `query` reports each successful semantic query's measures, dimensions and warehouse
  SQL to `ReactAnalytics::usage` (`tools::UsageRecorder`). A served host attaches the
  platform's `AnalyticsMetricSink` and runs the loop under an `analytics.run` root
  (`agentic-pipeline::react_served::observed`); a headless run attaches none. Raw
  `sql`, `verified` and failed queries record nothing.

## Rules

- Must NOT import any other domain crate (`agentic-automation`)
  or upward crates (`agentic-http`, `agentic-pipeline`).
- May import `agentic-core` (including the `connector` contract, the react loop and the `llm` chat port); not `agentic-runtime` or `agentic-llm` (domain R7) nor `agentic-connector`, the drivers (domain R3). A brief agent's chat is an `Arc<dyn agentic_core::llm::LlmChat>` built by the
  `LlmClientFactory` the composition root passes; `agentic_llm::ProviderClientFactory` is the
  adapter.
- Agent-file keys only the old engine read (`validation`, `semantic_engine`, most of
  `states:`, `runtime`) still parse, so a file holding them loads; `agentic_pipeline::react_config`
  reports them as ignored.
- Domain events implement `DomainEvents` trait from core.
- `event_handler()`'s `should_accumulate` names the events that appear in `StepEnd` metadata.
