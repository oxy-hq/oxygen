# agentic-automation

Sibling domain alongside `agentic-analytics`. Owns two surfaces:

1. The **stateless decision runner** — Temporal-style: a single `WorkflowDecider::decide`
   call computes the next action from durable state, and `commit_decision` atomically
   persists the state patch, emitted events, and any terminal queue/run transition.
   No long-lived in-memory channels survive a decision boundary, so crashes resume
   from the DB cleanly.

2. The **subrun search adapter** (`OxyAutomationRunner`; `OxyProcedureRunner`
   is a back-compat `pub use` alias) — concrete impl of
   `agentic_core::subrun::SubrunRunner` used by the analytics domain to
   discover `.procedure.yml` / `.automation.yml` / `.sql` files that match a
   user question. Execution itself goes through the coordinator/worker
   path, not the trait.

The cross-domain contract (`SubrunRunner`, `SubrunStep`, `SubrunRef`,
`OxyCommentBlock`, `parse_oxy_comment_block`) lives in
`agentic_core::subrun`. `agentic-pipeline` is the only crate that
wires this concrete impl into other domains — workflow itself doesn't
know which domains consume it.

## Key Types

### Stateless runner (decision-based)

```rust
// Pure decision function — no DB, no I/O.
pub struct WorkflowDecider { /* … */ }
impl WorkflowDecider {
    pub async fn decide(
        &self,
        state: WorkflowRunState,
        pending_child_answer: Option<ChildCompletion>,
        prior_state: Option<&WorkflowRunState>,
    ) -> (WorkflowRunState, WorkflowDecision);
}

// Durable state row persisted in `agentic_workflow_state`.
pub struct WorkflowRunState {
    pub run_id: String,
    pub workflow: WorkflowConfig,
    pub results: HashMap<String, Value>,
    pub step_hashes: HashMap<String, String>,
    pub prior_step_hashes: HashMap<String, String>,  // pre-materialised cache
    pub prior_results: HashMap<String, Value>,
    pub decision_version: i64,                       // optimistic concurrency
    // …
}

// Atomic state-patch + event-emit + queue-transition.
pub async fn commit_decision(db: &DatabaseConnection, commit: DecisionCommit)
    -> Result<CommitOutcome, DbErr>;
```

### Subrun search adapter

```rust
pub struct OxyAutomationRunner { /* … */ }
impl agentic_core::subrun::SubrunRunner for OxyAutomationRunner {
    async fn search(&self, query: &str) -> Vec<SubrunRef>;
}
```

Subrun lifecycle events are emitted directly by `WorkflowStepOrchestrator`
on the coordinator event channel:

- `subrun_started` — the full step DAG before execution
- `subrun_step_started` / `subrun_step_completed` — per-task progress
- `subrun_step_cache_hit` — step result reused from prior run
- `subrun_completed` — final success/failure

`WorkflowEventBridge` is retained as an empty placeholder for back-compat
with existing imports.

## Host injection

The crate is host-agnostic. Callers supply a `WorkspaceContext` impl
(`resolve_automation_yaml`, `get_connector`, `get_integration`, …) so the
runner stays decoupled from `oxy::*` types.

`WorkspaceContext` is three pieces, each in the crate that owns its types:
`agentic_core::connector::ConnectorProvider`, `oxy_airlayer_compat::query::SemanticWorkspace`
and `agentic_core::workspace_host::WorkspaceHost` (re-exported at
`agentic_runtime::workspace_host`). A blanket impl in
`src/workspace.rs` makes any type with all three a `WorkspaceContext`,
forwarding every method (defaults too). That is how the Oxy host,
`oxy_workspace_runtime::project_ctx::OxyProjectContext`, implements it without depending
on this crate (depth E7). Test fakes implement `WorkspaceContext` directly.
A method added to `WorkspaceContext` goes on one piece too, with the same
signature and default, and gets a forwarding line in the blanket impl; the
preview platform's `every_trait_method_is_overridden` test checks that the
pieces and the whole agree.

Second port: `AirwayAdmissionResolver` (`src/airway_admission.rs`). An
`airway` step queues the same `TaskSpec::Airway` a schedule does, so it must
carry the same `airway_source_config` admission — but resolving it needs a
`DatabaseConnection`, the run's `workspace_id` (which appears nowhere in this
crate), and the pipeline's `source_kind` (which lives in the referenced
`.airway.yml`, not the step config). The facade supplies all three via
`agentic_pipeline::airway_config::PipelineAirwayAdmissionResolver`, injected
with `AutomationDecider::with_airway_admission_resolver`. Both dispatch sites
(`step_decider.rs`, `step_orchestrator/mod.rs`) resolve **at dispatch**, where
the spec is built and before the coordinator writes the child's queue row —
though only `step_decider.rs` is on a production path; `AutomationStepOrchestrator`
is the actor the decider replaced and nothing constructs it outside its own
tests, so its injection point is parity for a future reviver, documented as such.
No resolver injected → airway's `permissive` / `production` default; a
resolver that errors **fails the step** rather than defaulting.

`Err` from the port means *determinate, or transient past all patience*: the
resolver owns the retry, because this crate has no error type richer than
`String` and no queue-level retry to defer to (the coordinator never retries — see
`crates/agentic/runtime/CLAUDE.md` — the root automation task doesn't opt into
queue-level retry via `retry_failed_root`, and `commit_decision` writes the terminal failure transactionally before
the coordinator sees an outcome). The facade impl classifies determinate
failures (unresolvable ref, unparseable YAML, malformed row) from transient ones
(reset connection, exhausted pool) and re-attempts only the latter, inside a
budget far smaller than the decision task's 60s queue lease.

## Extension table

`agentic_workflow_state` (managed by `WorkflowMigrator`, tracking table
`seaql_migrations_workflow`) — per-run Temporal-style state including the
pre-materialised prior-cache snapshot.

## Rules

- Depends on `agentic-core` (including the `connector` contract), `oxy-airlayer-compat` (the query compile, `agentic-semantic` until V3-b) and `oxy-config` (T0: the task definition, `oxy_config::model::Task`, which validation, the generated schemas and this runner all read; `config.rs` holds only the document shell, `AutomationConfig`); not on `agentic-connector`, the drivers (domain R3), nor on `agentic-runtime` (domain AC1d): the decision commit writes the run record and the decision task's queue row through `RunLedgerTx` and `TaskStore`, which the pipeline hands in as `DecisionPorts`.
  **No vendor client**: the `omni_query` and `looker_query` steps call the driven ports in
  `ports` (`OmniTopicQueries`, `LookerExploreQueries`), handed in as `StepPorts`, a required
  argument of `run_automation_step`; the adapters are `agentic_pipeline::bi_queries` (domain
  phase, wave D). A `semantic_query` step's rollup read goes the same way (`RollupReads`,
  adapter `agentic_pipeline::rollup_reads`, domain R6). A new step that calls an outside system takes a port the same way.
  **Does NOT depend on** `agentic-analytics`,
  `agentic-pipeline`, `agentic-http`, or `oxy`. No domain depends on
  another domain — cross-domain wiring lives in `agentic-pipeline`.
- **SQL is rendered with `render_sql_string(.., workspace.string_literal(database))`, never
  `render_jinja_string`.** The `sqlquote` filter escapes by the rule of the engine the SQL is
  sent to, and the host names that rule per database (`WorkspaceContext::string_literal`) without
  building a connector. `render_jinja_string` is for text no database reads (paths, prompts, HTTP
  parts): there `sqlquote` refuses a value holding a quote or a backslash, because no spelling of
  one is read the same on every engine. A new step type that sends SQL takes the first.
- **Every render goes through `render::render_bounded`, in an environment built by
  `automation_env*`.** Those set `oxy_shared::jinja::TEMPLATE_FUEL` (instructions per render or
  expression) and `render_bounded` caps output at `MAX_RENDERED_BYTES`; a bare `tmpl.render(..)`
  skips the output cap, and an expression's `eval` error goes through `name_the_limit` so a
  tripped limit is named in the step's error. `now(fmt=…)` with a format chrono rejects is a
  render error (it used to panic). Renders stay on the async worker: fuel bounds each one.
- Migrator is independent (`seaql_migrations_workflow`) so the workflow schema
  evolves without coordinating with runtime/analytics migrations.
- Used by `agentic-pipeline` directly (via `WorkflowDecider` +
  `commit_decision`) and indirectly by analytics (pipeline injects
  `OxyAutomationRunner` into `AnalyticsSolver` via `with_subrun_runner`).
