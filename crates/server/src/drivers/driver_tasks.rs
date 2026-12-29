//! The task kinds whose executors need the driver ports (depth agentic-4, B2).
//!
//! A surface's `TaskSeam` builds its executor from `oxy_surface_core::seams::TaskDeps`,
//! which cannot carry `AgenticDrivers` (app-core may not name `agentic-runtime`'s driver ports).
//! So an executor that runs agents is registered here, by this root, from the
//! same deps plus the drivers `build_custom_task_registry` is handed
//! (`agentic_surface::CustomTasks`). Each kind is therefore registered on every
//! driver unconditionally: it cannot be left out of a composition, so it no
//! longer needs `require_task_kinds`' check.
//!
//! The kinds: the health eval and the eval run (B2); the queued chat run, the
//! memory merge and the custom-app ask (B3); the custom-app procedure run and
//! the workspace preview's Airway sample (B4); a scheduled or manual Oxy
//! Function run (B4b); the workspace preview's change check and compare, which
//! read the workspace's Airhouse through the previews' context port (domain
//! S3-7); and the Airconductor pipeline kinds, whose page executor will invoke
//! source functions through the same function hosts (pipelines phase 2b,
//! `super::pipeline_tasks`).

use std::sync::Arc;

use agentic_core::task_executor::CustomTaskRegistry;
use agentic_runtime::app_function_task::APP_FUNCTION_KIND;
use agentic_runtime::drivers::AgenticDrivers;
use oxy_api_custom_apps_functions::app_function_executor::AppFunctionTaskExecutor;
use oxy_surface_core::seams::{SurfaceSeams, TaskDeps, TaskSeam};
use oxy_workspace_runtime::runtime_host::RuntimeHost;

/// The kinds [`register`] registers, as the strings stored in
/// `agentic_task_queue` rows. The composition's seams must not carry any of
/// them ([`require_task_kinds`] refuses to start), and the registry holds
/// every one with no seam at all (`recovery`'s `seam_tests`).
pub(crate) const KINDS: [&str; 13] = [
    "health_eval_workspace",
    "eval_run",
    "analytics_chat_run",
    "react_memory_merge",
    "custom_app_agent_ask",
    "custom_app_procedure_run",
    "preview_airway_sample",
    "app_function",
    "preview_analyze",
    "preview_compare",
    "pipeline_page",
    "pipeline_page_builtin",
    "pipeline_control",
];

/// The rollup cycle's kind, which `build_custom_task_registry` registers
/// itself (`PreaggTaskExecutor`).
pub(crate) const PREAGG_CYCLE_KIND: &str = "preagg_cycle";

/// Every kind this root registers itself, whatever the seams hand in: the
/// rollup cycle's, and the isolation probe's (`crate::isolation_probe`, built
/// over the isolation port this binary holds).
pub(crate) fn root_kinds() -> impl Iterator<Item = &'static str> {
    KINDS.into_iter().chain([
        PREAGG_CYCLE_KIND,
        crate::isolation_probe::ISOLATION_PROBE_KIND,
        crate::isolation_agent::ISOLATION_AGENT_KIND,
    ])
}

/// The startup check on the seams' task kinds, run by `oxy worker` and (through
/// [`require_custom_apps`]) `oxy serve` before anything is built.
///
/// First, no seam hands in a kind this root registers itself (`root_kinds`):
/// `build_custom_task_registry` is rebuilt on every drive, in background loops
/// that start after serving does, so its duplicate refusal
/// (`CustomTaskRegistry::register`) would panic one of those loops instead of
/// refusing the boot. Then `oxy-surface-core`'s check: every kind `oxy-app` queues
/// is handed in, and none twice. A composition that passes both registers
/// every kind exactly once, so the registry's panic is a backstop that cannot
/// fire.
pub fn require_task_kinds(tasks: &[TaskSeam]) -> Result<(), String> {
    if let Some(t) = tasks.iter().find(|t| root_kinds().any(|k| k == t.kind)) {
        return Err(format!(
            "task kind `{}` is registered twice: a surface seam hands it in, and \
             `oxy-server` registers it itself",
            t.kind
        ));
    }
    oxy_surface_core::seams::require_task_kinds(tasks)
}

/// `oxy serve`'s startup check: `SurfaceSeams::require_custom_apps`, and no
/// seam claims a kind this root registers ([`require_task_kinds`]).
pub fn require_custom_apps(seams: &SurfaceSeams) -> Result<(), String> {
    require_task_kinds(&seams.tasks)?;
    seams.require_custom_apps()
}

/// The host an executor's contexts are built with: this binary's runtime host
/// (`crate::runtime_host::runtime_host`). `TaskDeps` carried its ports until
/// domain S2-h1.
pub(crate) fn host() -> RuntimeHost {
    crate::runtime_host::runtime_host()
}

/// Register the executors that run agents through `drivers`: the analytics
/// ones ([`register_agent_runs`]), then the automation, airway and function
/// ones.
pub(super) fn register(
    reg: &mut CustomTaskRegistry,
    deps: &TaskDeps<'_>,
    drivers: &AgenticDrivers,
) {
    register_agent_runs(reg, deps, drivers);
    // The Airconductor pipeline kinds: the page executor runs an app
    // pipeline's pages through the same function hosts as `app_function`
    // (phase 2c); the control executor runs a reset or a rewind (phase 2d);
    // the built-in page still refuses.
    super::pipeline_tasks::register(
        reg,
        Arc::new(super::pipeline_page::PipelinePageExecutor {
            db: deps.db.clone(),
            hosts: crate::custom_apps_seams::custom_apps_function_hosts(
                crate::custom_apps_seams::query_executor(drivers),
                deps.preagg.clone(),
            ),
            queue: Arc::clone(deps.task_queue),
        }),
        Arc::new(super::pipeline_control::PipelineControlExecutor {
            db: deps.db.clone(),
        }),
    );
    // A custom app's automation run, queued by its start
    // (`automation_run::start_automation_run`). It builds its own context from
    // the caller the request authenticated, never from this driver's platform,
    // and runs its steps on the automation port (B4; a `TaskSeam` before).
    reg.register(
        oxy_api_custom_apps_agent::automation_run::task::PROCEDURE_RUN_KIND,
        Arc::new(
            oxy_api_custom_apps_agent::automation_run::executor::ProcedureRunExecutor {
                db: deps.db.clone(),
                workspaces: agent_workspaces(),
                automation: drivers.automation.clone(),
            },
        ),
    );
    // A scheduled or manual Oxy Function run. Its `ctx.semantic` resolves
    // rollups on the node draining the queue, the same way its HTTP-invoked
    // twin does, and its `ctx.airway` seeds through the airway port (B4b; a
    // `TaskSeam` in `custom_apps_seams` before).
    reg.register(
        APP_FUNCTION_KIND,
        Arc::new(AppFunctionTaskExecutor {
            db: deps.db.clone(),
            // The host factory over the shared data-plane query executor, as a
            // trait object, so the function module never imports
            // `data_plane::query`, the host ports and the node's preagg cache.
            hosts: crate::custom_apps_seams::custom_apps_function_hosts(
                crate::custom_apps_seams::query_executor(drivers),
                deps.preagg.clone(),
            ),
            // App events, as an event delivery's start reaches them (C5-prep).
            app_events: crate::custom_apps_seams::custom_apps_app_events_host(),
        }),
    );
    // A workspace preview's Airway sample, queued by the run queue's step.
    // Builds its own preview platform from the run row; destination only in
    // the preview's schemas on a confined Writer. Started on the airway port
    // (B4; a `TaskSeam` in `oxy-api-previews` before).
    reg.register(
        agentic_runtime::preview_sample::PREVIEW_AIRWAY_SAMPLE,
        Arc::new(
            oxy_api_previews::sample::PreviewAirwaySampleExecutor::airhouse(
                deps.db.clone(),
                preview_contexts(),
                drivers.airway.clone(),
            ),
        ),
    );
    // A workspace preview's change check, queued by the compile worker, and
    // the compare of a finished transform build with live, queued by its
    // maintenance: both read the workspace's Airhouse through the previews'
    // context port, which a seam cannot carry (domain S3-7; `TaskSeam`s in
    // `oxy-api-previews` before). The check judges each pipeline on the airway
    // port (PV-C).
    reg.register(
        oxy_previews::queue::analyze::PREVIEW_ANALYZE_KIND,
        Arc::new(oxy_api_previews::analyze::PreviewAnalyzeExecutor::airhouse(
            deps.db.clone(),
            Arc::clone(deps.run_queue),
            preview_contexts(),
            drivers.airway.clone(),
        )),
    );
    reg.register(
        oxy_previews::queue::compare::PREVIEW_COMPARE_KIND,
        Arc::new(oxy_api_previews::compare::PreviewCompareExecutor::airhouse(
            deps.db.clone(),
            preview_contexts(),
        )),
    );
}

/// The previews' context port over this binary's runtime host (domain S3-7).
fn preview_contexts() -> Arc<dyn oxy_api_previews::ports::PreviewContexts> {
    crate::surface_contexts::previews::PreviewContextsAdapter::port(host())
}

/// `oxy-api-custom-apps-agent`'s port, which the ask's and the automation
/// run's executors build their caller's context through, over this binary's
/// runtime host.
fn agent_workspaces() -> Arc<dyn oxy_api_custom_apps_agent::ports::AgentWorkspaces> {
    crate::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(host())
}

/// The executors that run analytics agents: the health eval and the eval run
/// (B2), the queued chat run, the memory merge and the custom-app ask (B3).
fn register_agent_runs(
    reg: &mut CustomTaskRegistry,
    deps: &TaskDeps<'_>,
    drivers: &AgenticDrivers,
) {
    // One workspace's health eval: its smoke test's agent probe runs headless.
    reg.register(
        oxy_api_workspace_health::executor::HEALTH_EVAL_KIND,
        Arc::new(oxy_api_workspace_health::executor::HealthEvalTaskExecutor {
            db: deps.db.clone(),
            workspaces: crate::surface_contexts::health::HealthWorkspacesAdapter::port(host()),
            analytics: drivers.analytics.clone(),
            // The ops alert's adapter (the domain's `AlertPoster` port).
            alerts: Arc::new(oxy_api_workspace_health::slack_alerts::SlackAlertPoster::new()),
            // The compiled `config.yml` read its config check goes through.
            revisions: oxy_compile_runtime::compiled_revisions(),
        }),
    );
    // One eval run: its agents run headless, and its notes merge.
    reg.register(
        oxy_api_eval::runs::executor::EVAL_RUN_KIND,
        Arc::new(oxy_api_eval::runs::executor::EvalRunExecutor {
            db: deps.db.clone(),
            contexts: crate::surface_contexts::eval::EvalContextsAdapter::port(host()),
            // A served chat's rollups: an eval scores the answer a chat gives.
            preagg: deps.preagg.clone(),
            analytics: drivers.analytics.clone(),
        }),
    );
    // A queued chat run (`/analytics`, depth agentic-4 B3): started through
    // the analytics port, as the requester the run records, never as this
    // driver, and at most once (`agentic_runtime::queued_run::attempt` on the
    // port's execution stamp).
    reg.register(
        agentic_runtime::queued_run::CHAT_RUN_KIND,
        Arc::new(oxy_api_threads::chat_run::ChatRunExecutor {
            db: deps.db.clone(),
            requesters: crate::surface_contexts::threads::RequesterContextsAdapter::port(host()),
            analytics: drivers.analytics.clone(),
        }),
    );
    // A served chat's memory merge, as the run's requester (B3).
    reg.register(
        agentic_runtime::queued_run::memory_merge::MEMORY_MERGE_KIND,
        Arc::new(oxy_api_threads::memory_merge::MemoryMergeExecutor {
            db: deps.db.clone(),
            requesters: crate::surface_contexts::threads::RequesterContextsAdapter::port(host()),
            analytics: drivers.analytics.clone(),
        }),
    );
    // A custom app's ask: every live one is queued by its start
    // (`agent_ask::start`). It builds its own context from the caller the
    // request authenticated, read off the run row, never from this driver's
    // subject-less platform (B3; a `TaskSeam` in `custom_apps_seams` before).
    reg.register(
        oxy_api_custom_apps_agent::agent_ask::task::AGENT_ASK_KIND,
        Arc::new(
            oxy_api_custom_apps_agent::agent_ask::executor::AgentAskExecutor {
                db: deps.db.clone(),
                workspaces: agent_workspaces(),
                analytics: drivers.analytics.clone(),
            },
        ),
    );
}

#[cfg(test)]
mod tests {
    /// [`super::KINDS`] is the executors' own constants, in that order.
    #[test]
    fn the_kinds_are_the_executors_constants() {
        assert_eq!(
            super::KINDS,
            [
                oxy_api_workspace_health::executor::HEALTH_EVAL_KIND,
                oxy_api_eval::runs::executor::EVAL_RUN_KIND,
                agentic_runtime::queued_run::CHAT_RUN_KIND,
                agentic_runtime::queued_run::memory_merge::MEMORY_MERGE_KIND,
                oxy_api_custom_apps_agent::agent_ask::task::AGENT_ASK_KIND,
                oxy_api_custom_apps_agent::automation_run::task::PROCEDURE_RUN_KIND,
                agentic_runtime::preview_sample::PREVIEW_AIRWAY_SAMPLE,
                agentic_runtime::app_function_task::APP_FUNCTION_KIND,
                oxy_previews::queue::analyze::PREVIEW_ANALYZE_KIND,
                oxy_previews::queue::compare::PREVIEW_COMPARE_KIND,
                agentic_core::pipeline_task::PIPELINE_PAGE_KIND,
                agentic_core::pipeline_task::PIPELINE_PAGE_BUILTIN_KIND,
                agentic_core::pipeline_task::PIPELINE_CONTROL_KIND,
            ]
        );
    }
}
