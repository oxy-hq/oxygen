//! The host ports this binary hands the workspace runtime (depth E3): the
//! compile runtime's lazy compile, behind `oxy_compile::LazyCompile`. Built
//! here, the composition root, and passed to `AppState`, the workspace
//! middleware's state, the drivers and the task executors as a required value.

use oxy_compile::CompileHost;
use oxy_workspace_runtime::runtime_host::RuntimeHost;

/// The compile ports `AppState::compile_host` carries, enqueueing their
/// compile tasks on [`task_queue`].
pub fn compile_host() -> CompileHost {
    oxy_compile_runtime::reconcile::enqueue::compile_host(task_queue())
}

/// What runs a `TaskSpec::Compile`: `AppState::compile_dispatcher` carries
/// it, and every context's host holds it. Its workers enqueue the post-promote
/// rollup cycle on [`task_queue`].
pub fn compile_dispatcher()
-> std::sync::Arc<dyn agentic_runtime::compile_dispatch::CompileDispatcherFactory> {
    std::sync::Arc::new(crate::compile_dispatcher::OxyCompileDispatcherFactory {
        queue: task_queue(),
    })
}

/// The kernel `RunQueue` port (domain R2) over its one adapter, the runtime's
/// durable queue: how a domain queues a run of its own without naming the
/// runtime. The one place this binary names it, passed down as a required
/// value: a scan's Insights delivery, scheduled ([`monitoring`]) or manual (the
/// metric-monitoring surface's state), the notifications hooks' run notices
/// (`NotificationsSeam::install`), the console's test notification, the
/// publish saga's build checks (`Publisher::run_queue`) and the task executors
/// (`TaskDeps::run_queue`) queue through it. Its root tasks go on
/// [`task_queue`].
pub fn run_queue()
-> std::sync::Arc<dyn agentic_core::run_queue::RunQueue<sea_orm::DatabaseTransaction>> {
    std::sync::Arc::new(agentic_runtime::run_queue::DurableRunQueue::new(
        task_queue(),
    ))
}

/// The kernel `TaskQueue` port over the durable task queue (ac1f-5): what a
/// surface enqueues a task through, on its caller's transaction. The one place
/// this binary names the adapter, handed to each surface as a required value,
/// so the surfaces name no queue code and the queue can leave agentic-runtime
/// as a pure move.
pub fn task_queue()
-> std::sync::Arc<dyn agentic_core::task_queue::TaskQueue<sea_orm::DatabaseTransaction>> {
    std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue)
}

/// The same adapter as [`task_queue`] on a bare connection: what a surface
/// reads a run's root task through where it holds no transaction (the promote
/// checks' `functions` settle, through `agentic_runtime::run_store`).
pub fn task_reads()
-> std::sync::Arc<dyn agentic_core::task_queue::TaskQueue<sea_orm::DatabaseConnection>> {
    std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue)
}

/// The run observers (domain AC0b): what every `RuntimeState` this binary
/// builds reports to when a root run ends or stops for input, raising the
/// `oxy.run_failed` / `oxy.ask_finished` / `oxy.ask_waiting` notices, and
/// where a run's task that wrote a workspace's lake says so (the read plane's
/// fan-out, `custom_apps_read_plane::lake_writes`). Their deliveries queue
/// through [`run_queue`]. Required by every state, so a state built here can
/// never silently tell nobody.
pub fn run_observers() -> agentic_runtime::state::RunObservers {
    oxy_api_notifications::run_observers(run_queue(), crate::custom_apps_read_plane::lake_writes())
}

/// What the queue's dead letters and the reaper end a run through: the run
/// ledger in Postgres, and [`run_observers`] (domain AC1e-0c).
pub fn dead_letter_ports() -> oxy_airconductor::crud::DeadLetterPorts {
    agentic_pipeline::drivers::dead_letter_ports(&run_observers())
}

/// What this process tells the queue's worker registry about itself
/// (`agentic_workers`, read by the staff console's Workers tab): its role, this
/// binary's version and commit, and its in-flight cap for queue work.
///
/// `registers_idle`: `true` from `oxy worker`, which exists to drain the queue
/// and should be visible while idle; `false` from `oxy serve`, which registers
/// once it has first driven queue work (see `FleetMember::registers_idle`).
pub fn fleet_member(registers_idle: bool) -> oxy_airconductor::background::FleetMember {
    let caps = crate::worker_metrics::ConcurrencyCaps::from_env();
    oxy_airconductor::background::FleetMember {
        role: oxy_shared::fleet_role::current_process_role()
            .as_str()
            .to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        // Read at build time, as `oxy worker`'s banner reads it.
        commit_sha: option_env!("GITHUB_SHA").map(str::to_string),
        max_inflight: i32::try_from(caps.other).unwrap_or(i32::MAX),
        registers_idle,
    }
}

/// The preview queue's two run ports (domain R7), for the driver's preview
/// tick (`oxy_previews::queue::sweep`): [`run_queue`] for the runs it starts
/// and compares it queues, and the runtime's `RunControl` adapter for the
/// overdue runs it stops and retires, telling [`run_observers`] of each. The other preview-run writers (the
/// previews surface, the staging compile's change check, the custom-app
/// preview mode) take [`run_queue`] alone.
pub fn preview_runs() -> oxy_previews::queue::PreviewRuns {
    oxy_previews::queue::PreviewRuns {
        queue: run_queue(),
        control: std::sync::Arc::new(agentic_runtime::run_control::DurableRunControl::new(
            agentic_pipeline::drivers::retire_ports(&run_observers()),
        )),
    }
}

/// The metric-monitoring ports (depth E9d): `AppState::monitoring` carries
/// them, and every context's host holds them. A scan queues
/// its Insights delivery through [`run_queue`].
pub fn monitoring() -> std::sync::Arc<
    dyn oxy_workspace_runtime::runtime_host::MonitoringAdapters<sea_orm::DatabaseConnection>,
> {
    oxy_metric_monitoring::monitoring::adapters(run_queue())
}

/// The workspace runtime's host ports, over [`compile_host`],
/// [`compile_dispatcher`] and [`monitoring`].
pub fn runtime_host() -> RuntimeHost {
    RuntimeHost::new(oxy_workspace_runtime::runtime_host::RuntimeHostParts {
        compile: compile_host(),
        dispatcher: compile_dispatcher(),
        monitoring: monitoring(),
        revisions: oxy_compile_runtime::compiled_revisions(),
        pool_ceiling: oxy_surface_core::config::BootConfig::current()
            .airhouse_pool
            .ceiling(),
        workspace_opener: crate::workspace_ports::workspace_opener(),
        local_duckdb: crate::workspace_ports::local_duckdb(),
        feature_flags: crate::workspace_ports::feature_flags(),
        metric_usage: crate::workspace_ports::metric_usage(),
        llm_call_gate: crate::llm_call_gate::PgLlmCallGate::process_pool(),
    })
}

/// The Slack integration's background work (`oxy_api_slack::boot`), with the
/// host ports its Socket Mode runs build their context with and the analytics
/// driver port they run on (no rollup cache: Socket Mode has no `AppState`).
pub fn start_slack_background(
    analytics: std::sync::Arc<dyn agentic_runtime::drivers::AnalyticsRuns>,
) {
    oxy_api_slack::boot::start_background(oxy_api_slack::events::execution::SlackRunHost {
        preagg: Default::default(),
        contexts: crate::surface_contexts::slack::SlackContextsAdapter::port(runtime_host()),
        analytics,
        revisions: oxy_compile_runtime::compiled_revisions(),
        opener: crate::workspace_ports::workspace_opener(),
    });
}

/// The decision surface's ports (`crate::decision_ports`) over [`runtime_host`] and
/// [`task_queue`].
pub fn decision_ports() -> oxy_surface_core::decision_ports::DecisionPorts {
    crate::decision_ports::decision_ports(
        runtime_host(),
        crate::workspace_ports::tenancy_membership(),
        crate::decision_experiments::port(),
        task_queue(),
    )
}
