//! The `oxy-api-previews` integration group — one binary, like every crate's
//! `tests/integration/` (see the repo `CLAUDE.md`). Add a case as a `mod` here
//! rather than a new top-level `tests/*.rs`.
//!
//! These modules moved out of `oxy-app`'s `platform` group with the previews
//! surface (2026-11-14): `oxy-app` cannot depend on this crate, so its test
//! binaries can no longer name the handlers, the executors or the run sweep.
//!
//! They reuse `oxy-app`'s per-test harness through the `#[path]` below — the
//! same file the `oxy-app` groups include — so every test gets its own database
//! cloned from a per-run template. That puts this binary in nextest's
//! `db-per-test` group (`.config/nextest.toml`), as the `platform` binary was.
//! `previews_from_git` also borrows the commit-compile world `oxy-app`'s
//! `compile_from_git` and `compile_request` tests build (a GitHub commit
//! archive, a PAT-connected workspace, a worker's drive loop), included the
//! same way. `admin_staff_scope` includes the staff-scope fixture of
//! `oxy-app`'s `platform` group by path, for the compile console's cases
//! (admin split, PR 6).

#[path = "../../../../tooling/test-utils/harness/mod.rs"]
mod common;
#[path = "../../../../tooling/test-utils/harness/durable_run_queue.rs"]
mod durable_run_queue;

// Shared with `oxy-app`'s tests, which use more of each than
// `previews_from_git` does.
#[path = "../../../../tooling/test-utils/harness/compile_from_git_support.rs"]
#[allow(dead_code)]
mod compile_from_git_support;
#[path = "../../../../tooling/test-utils/harness/compile_request_fixture.rs"]
#[allow(dead_code)]
mod compile_request_fixture;

/// Under the names the included fixture and `previews_from_git` use.
mod compile_from_git {
    pub(crate) use crate::compile_from_git_support::*;
}
/// The run resolver the `compile_from_git_support` harness drives with: the
/// production preview resolver on the unconfigured preview Airhouse.
pub(crate) fn harness_run_resolver(
    db: &sea_orm::DatabaseConnection,
) -> std::sync::Arc<dyn agentic_pipeline::platform::RunPlatformResolver> {
    oxy_api_previews::preview_runtime::PreviewRunResolver::shared(
        db,
        crate::compile_from_git_support::UnconfiguredPreviewAirhouse::shared(),
        crate::preview_contexts::PreviewContextsAdapter::port(
            oxy_workspace_runtime::runtime_host::RuntimeHost::new(
                oxy_workspace_runtime::runtime_host::RuntimeHostParts {
                    compile: oxy_compile_runtime::reconcile::enqueue::compile_host(
                        std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
                    ),
                    dispatcher: std::sync::Arc::new(
                        crate::compile_dispatcher::OxyCompileDispatcherFactory {
                            queue: std::sync::Arc::new(
                                oxy_airconductor::task_queue::DurableTaskQueue,
                            ),
                        },
                    ),
                    monitoring: crate::no_monitoring::adapters(),
                    revisions: oxy_compile_runtime::compiled_revisions(),
                    pool_ceiling: oxy_surface_core::config::BootConfig::current()
                        .airhouse_pool
                        .ceiling(),
                    workspace_opener: crate::workspace_ports::workspace_opener(),
                    local_duckdb: crate::workspace_ports::local_duckdb(),
                    feature_flags: crate::workspace_ports::feature_flags(),
                    metric_usage: crate::workspace_ports::metric_usage(),
                    llm_call_gate: crate::open_llm_gate::gate(),
                },
            ),
        ),
        agentic_runtime::state::RunObservers::none(),
        std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
    )
}

mod compile_request {
    pub(crate) use crate::compile_request_fixture as fixture;
}

mod admin_staff_scope;
mod preview_api_state;

/// The preview queue's run ports over the runtime's adapters, as `oxy-server`'s
/// `runtime_host::preview_runs` builds them for the driver's sweep (domain R7).
pub(crate) fn preview_runs_ports() -> oxy_previews::queue::PreviewRuns {
    oxy_previews::queue::PreviewRuns {
        queue: crate::durable_run_queue::run_queue_arc(),
        control: std::sync::Arc::new(agentic_runtime::run_control::DurableRunControl::new(
            agentic_runtime::crud::RetirePorts::new(
                std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
                std::sync::Arc::new(agentic_runtime::run_ledger::DurableRunLedger),
                agentic_runtime::state::RunObservers::none(),
            ),
        )),
    }
}
mod preview_routes;
mod preview_runs;
mod preview_samples;
mod preview_sources;
mod preview_ttl;
mod previews_e2e;
mod previews_from_git;
mod workspace_previews_lifecycle;
mod workspace_previews_serving;

/// `oxy-server`'s compile dispatcher, for the tests here that drive compiles
/// (depth E3: it left this crate for the composition root).
#[path = "../../../../server/src/compile_dispatcher.rs"]
mod compile_dispatcher;

#[path = "../../../../tooling/test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[path = "../../../../tooling/test-utils/harness/open_llm_gate.rs"]
mod open_llm_gate;
#[path = "../../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;

/// `oxy-server`'s previews context adapter (domain S3-7), which the
/// resolvers and executors here open previews through.
#[path = "../../../../server/src/surface_contexts/previews.rs"]
mod preview_contexts;

/// The production preview resolver over the workspace's Airhouse, its
/// previews opened on `host`, reporting a retired run to nobody.
pub(crate) fn preview_resolver(
    db: &sea_orm::DatabaseConnection,
    host: oxy_workspace_runtime::runtime_host::RuntimeHost,
) -> oxy_api_previews::preview_runtime::PreviewRunResolver {
    oxy_api_previews::preview_runtime::PreviewRunResolver::new(
        db.clone(),
        oxy_api_previews::airhouse_ports::WorkspaceAirhouse::shared(contexts()),
        preview_contexts::PreviewContextsAdapter::port(host),
        agentic_runtime::state::RunObservers::none(),
        std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
    )
}

/// The previews' context port over [`runtime_host`].
pub(crate) fn contexts() -> std::sync::Arc<dyn oxy_api_previews::ports::PreviewContexts> {
    preview_contexts::PreviewContextsAdapter::port(runtime_host())
}

/// Production's airway driver port over `db` (depth agentic-4 B4): the change
/// check and the sample go through it.
pub(crate) fn airway_port(
    db: &sea_orm::DatabaseConnection,
) -> std::sync::Arc<dyn agentic_runtime::drivers::AirwayRuns> {
    agentic_pipeline::drivers::PipelineDrivers::agentic_drivers(
        agentic_pipeline::drivers::PipelineDeps {
            db: db.clone(),
            runtime: std::sync::Arc::new(agentic_runtime::state::RuntimeState::telling_nobody()),
            router: agentic_core::task_router::noop_router(),
        },
    )
    .airway
}

/// The runtime host the previews' routers and workers here are built with:
/// production's compile dispatcher, no monitoring, and the real workspace and
/// feature-flags ports.
fn runtime_host() -> oxy_workspace_runtime::runtime_host::RuntimeHost {
    oxy_workspace_runtime::runtime_host::RuntimeHost::new(
        oxy_workspace_runtime::runtime_host::RuntimeHostParts {
            compile: oxy_compile_runtime::reconcile::enqueue::compile_host(std::sync::Arc::new(
                oxy_airconductor::task_queue::DurableTaskQueue,
            )),
            dispatcher: std::sync::Arc::new(compile_dispatcher::OxyCompileDispatcherFactory {
                queue: std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
            }),
            monitoring: no_monitoring::adapters(),
            revisions: oxy_compile_runtime::compiled_revisions(),
            pool_ceiling: oxy_surface_core::config::BootConfig::current()
                .airhouse_pool
                .ceiling(),
            workspace_opener: workspace_ports::workspace_opener(),
            local_duckdb: workspace_ports::local_duckdb(),
            feature_flags: workspace_ports::feature_flags(),
            metric_usage: workspace_ports::metric_usage(),
            llm_call_gate: crate::open_llm_gate::gate(),
        },
    )
}

/// `oxy-server`'s `IdeForwarder`, the other port the workspace middleware is
/// mounted with (depth E10: its fail-safe relay to the ide node).
#[path = "../../../../server/src/ide_forwarder.rs"]
mod ide_forwarder;
/// The relay `ide_forwarder` calls, `oxy-server`'s since domain S2-j (it was
/// `oxy_surface_core::pods::ide_proxy`), included beside it so the forwarder
/// relays exactly as production's does.
#[path = "../../../../server/src/ide_proxy.rs"]
mod ide_proxy;
/// `oxy-server`'s `PlatformPublisher`, for the routers here that mount
/// `workspace_middleware` (depth E6, 5/5: the workspace runtime publishes the
/// facade's platform handle through it).
#[path = "../../../../server/src/platform_publisher.rs"]
mod platform_publisher;
/// `oxy-server`'s builder of the workspace middleware's request state (depth
/// E11: the runtime no longer names `AppState`). The tests build it with
/// `from_parts`, since this crate cannot name `AppState` (domain S1-6c).
#[path = "../../../../server/src/workspace_request_state.rs"]
mod workspace_request_state;
