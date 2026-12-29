//! # agentic-core
//!
//! What every agentic crate agrees on, with no I/O and no other agentic crate
//! below it: the react tool loop ([`react`]), the event vocabulary
//! ([`events`], [`analytics_events`], [`ui_stream`]), the LLM contract
//! ([`llm`]), the warehouse connector contract ([`connector`]), and the ports
//! through which a domain queues, stops, reads and hosts a run.

/// [`airconductor`], the job orchestrator's plain vocabulary: a running
/// task's handle, a queue row's scope and terminal-write outcome, the
/// heartbeat and delegation timeout, the run-event wake (domain AC1a).
pub mod airconductor;
/// [`airway_request::StartAirwayRequest`], the inputs to start an airway run,
/// and [`airway_request::ResolvedPipelineDestination`] (domain R1, from
/// `agentic-runtime`, which re-exports this and the other vocabulary modules).
pub mod airway_request;
/// [`airway_reset::ResetSchemaError`] and the cursor-reset vocabulary an airway
/// reset answers with (domain R5, from `agentic-ports`).
pub mod airway_reset;
/// The analytics domain's event and chart vocabulary (domain backlog,
/// `oxy-api-slack -> agentic-analytics`).
pub mod analytics_events;
/// [`app_function_task::AppFunctionTask`], the payload of a queued app-function
/// run (domain R5, from `agentic-ports`).
pub mod app_function_task;
/// [`automation_runs`], the automation run records a driver reads back (domain
/// R5, from `agentic-ports`).
pub mod automation_runs;
/// [`completion_policy::CompletionPolicy`] and
/// [`completion_policy::DelegationResolver`], what the coordinator asks a
/// domain when a task finishes or a delegation names a target (domain AC1a).
pub mod completion_policy;
/// Concurrency groups: at most N queued runs of one named group leased at
/// once (`internal-docs/2026-12-21-app-task-groups-design.md` §3.1).
pub mod concurrency_group;
/// The warehouse connector contract (domain wave R3); backends in `agentic-connector`.
pub mod connector;
/// [`customer_runs::exclude_daemon_runs`] and [`customer_runs::customer_run_sql`],
/// which `agentic_runs` rows are a customer's own work, as SQL predicates.
pub mod customer_runs;
pub mod delegation;
pub mod evaluator;
// `event_registry` and `handle` moved down from `agentic_runtime::lifecycle`
// (domain R7) so the domains name core, not the runtime; the runtime
// re-exports both at their old paths.
pub mod event_registry;
pub mod events;
/// Execution limits: how long one attempt of a queued task may run
/// (`internal-docs/worker-fleet.md`, "Every attempt has an execution limit").
pub mod execution_limit;
pub mod handle;
pub mod hub_task;
pub mod human_input;
/// Lanes: which group of run kinds a run is in, and the room an operator's
/// limits leave in each (`internal-docs/airconductor-workloads.md` §1).
pub mod lane;
pub mod llm;
/// The `pipelines` block of an app's manifest: its parse, the page limits and
/// the checks that need nothing else (pipelines design §4.1, §5.3).
pub mod pipeline_manifest;
/// The task kinds of an Airconductor pipeline (`pipeline_page`,
/// `pipeline_page_builtin`, `pipeline_control`), their payloads and the
/// pipeline's concurrency group (pipelines design §3.1–§3.2, phase 2b).
pub mod pipeline_task;
/// [`preagg_event::PreaggEvent`], the events a `preagg_cycle` task emits.
pub mod preagg_event;
/// Preview-scoped names: `preview:<run_id>:<name>`.
pub mod preview_names;
/// The workspace-preview Airway sample's task kind and sandbox source (domain
/// R7, from `agentic-runtime`).
pub mod preview_sample;
/// [`preview_scope::PreviewScope`], the preview a platform drives, and
/// [`preview_scope::AirwayStepMode`].
pub mod preview_scope;
pub mod react;
/// [`requester::Requester`], who a run was started for.
pub mod requester;
pub mod result;
/// [`run_control::RunControl`], the port a domain stops its own run through (domain R7).
pub mod run_control;
/// [`run_ledger::RunLedger`], the port the orchestrator drives a run's record
/// through (domain AC0b), [`run_ledger::RunWakes`], the in-process wake-ups and
/// status cache beside it (domain AC1b), and [`run_ledger::RunStatus`].
pub mod run_ledger;
/// [`run_observers::RunObservers`], what the host is told when a root run
/// ends or stops for input (domain AC1b, from `agentic-runtime`).
pub mod run_observers;
/// [`run_queue::RunQueue`], the port a domain queues its own run through (domain R2).
pub mod run_queue;
/// [`run_store::RunStore`], the port a domain reads a run's state through (domain R7).
pub mod run_store;
/// [`schedule_fire`], a schedule's fire-now and backfill requests (domain R5,
/// from `agentic-ports`).
pub mod schedule_fire;
/// [`step_review::HttpReview`] and [`step_review::SqlReview`], a host's
/// answers about a step's side effect before it runs.
pub mod step_review;
pub mod subrun;
/// [`task_executor::TaskExecutor`], what the worker hands a claimed task to,
/// and the registries that dispatch it by kind (domain AC1a).
pub mod task_executor;
/// [`task_kind::TaskKind`], the key a queued task is dispatched by (domain
/// AC0a), and the `source_type` each stored task maps to.
pub mod task_kind;
/// [`task_payload::TaskPayload`], a task kind's own payload type, owned by
/// the crate that runs the kind (domain AC0a part 2), and the door between it
/// and the stored [`delegation::TaskSpec`].
pub mod task_payload;
/// [`task_queue::TaskQueue`] and [`task_queue::TaskStore`], the ports the
/// orchestrator's queue is reached through (domain AC1c).
pub mod task_queue;
/// [`task_router::TaskRouter`], how a worker is woken when work may be
/// waiting (domain AC1a), and its no-op implementation `NoopTaskRouter`.
pub mod task_router;
/// [`thinking_mode::ThinkingMode`], a run's thinking preset (domain R5, from
/// `agentic-ports`).
pub mod thinking_mode;
pub mod tools;
pub mod transport;
pub mod ui_stream;
/// [`workspace_host::WorkspaceHost`], what a run asks of the workspace it
/// runs in (paths, compiled artifacts, integrations, secrets, reviews).
pub mod workspace_host;

pub use evaluator::{ConsistencyEvaluator, EvalError, EvalResult};

pub use delegation::{
    BackoffStrategy, ClaimEpoch, DelegationItem, DelegationTarget, FanoutFailurePolicy, NO_CLAIM,
    ResolvedAdmission, RetryPolicy, SuspendReason, TaskAssignment, TaskOutcome, TaskPolicy,
    TaskSpec,
};
pub use events::{CoreEvent, DomainEvents, Event, EventStream, HumanInputQuestion, Outcome};
pub use human_input::SuspendedRunData;
pub use result::{CellValue, QueryResult, QueryRow};
pub use subrun::{OxyCommentBlock, SubrunStep, parse_oxy_comment_block};
pub use task_kind::TaskKind;
pub use tools::{ToolDef, ToolError};
pub use transport::{CoordinatorTransport, TransportError, WorkerMessage, WorkerTransport};
pub use ui_stream::{UiBlock, UiTransformState, serialize_ui_block};
