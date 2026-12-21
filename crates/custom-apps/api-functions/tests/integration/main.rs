//! The functions surface's integration tests (`oxy-api-custom-apps-functions`,
//! custom-apps split C8): the cases that drive only this crate, over the shared
//! harness and the ports `oxy-server` builds.
//!
//! One binary for the crate; add a case as a `mod` here rather than a new
//! `tests/*.rs`. A test that also drives another custom-apps surface stays in
//! `oxy-api-custom-apps`' group, which reaches this crate through `oxy-server`'s
//! door (`oxy_server::custom_apps_functions_door`), never a dependency.
//!
//! The host's own cases stay here too (custom-apps functions split F5, decision
//! D5): they name `oxy-custom-apps-host` through a dev-dependency.
//!
//! | Module | Proves |
//! | ------ | ------ |
//! | `platform_facts` | `build_platform_facts` (the data behind `ctx.platform.facts()`): staff count in the totals and in no `*People` count; `lastActivityAt` moves only on a customer's own activity (never staff, an unattended run or a thread nobody owns) and is null past its 180-day horizon; staging views, invocations and promotes count nowhere; `weekly` lines up with `weeks` (clamped to 1..=26), `last7d` is the rolling seven days; only an internal org (`OXY_INTERNAL_ORGS`) is `internal`; the host op's gate (capability, then the internal orgs) passes the staff org and refuses a customer's, in staging too, the reply is cached, and a database error reaches the function as `PlatformFactsUnavailable` with no Postgres text |
//! | `staging_airhouse_sibling` | staging's `ctx.airhouse` appends and execs land in the sibling `app_<writer>__staging` on a connection scoped to it, never in the app's schema; its queries read production's |
//! | `app_function_tasks` | `ctx.tasks.enqueue` through the real host and `oxy-server`'s project context onto the durable queue: a `task` run of the app's own function in the caller's environment with its wake and no body; a live key joins (`deduped`); an unknown target or one not marked task in the build the environment serves, a read-only host, a 9th enqueue and a 17th live task are refused before anything is queued; any task a task's run queues waits 5 s; `ctx.tasks.hold` keeps the caller's environment's queued task out of the selection (not another environment's) until `release`, a read-only host reads but cannot change the hold, a renewal keeps `since` |
//! | `llm_usage` | the `ctx.llm.complete` usage row against Postgres: the additive upsert across calls on one UTC day, the split by model and day, the pause read, and the cascade with the app |
//! | `llm_refused_key` | `ctx.llm.complete` naming a key the storage plane refuses (a short key, another app's silo), through the real host: `LlmBadRequest: storage access denied: ...`, in storage's own words; the missing-capability refusal stays unlabelled |
//! | `canary_coverage` | source scans: every host op in `HOST_OPS` is declared by a platform-canary step (`STEP_OPS` in the canary's `steps.ts`), or exempted with a reason; a declared op the host lacks is refused |
//! | `app_preflight` | the deploy preflight's raw SQL over prod's live apps, against Postgres |
//! | `frontline_app_grant` | the custom-app gate's frontline term and the org directory it feeds, against a real database |
//! | `oxygen_access` | `ctx.oxygen.*` through the real host: refused until approved, then run as the app's service account |
//! | `sandbox_companies` | the registered QuickBooks sandbox companies a provider-sandbox `ctx.fetch` may reach, through the host port production wires: the workspace's own preview sources' realm ids, nobody else's |

#[path = "../../../../tooling/test-utils/harness/mod.rs"]
mod common;

/// The seeding and pointer helpers the app-environment tests share, under the
/// name `oxy-api-custom-apps`' group gives them.
#[path = "../../../../tooling/test-utils/harness/custom_apps/app_environments_fixture.rs"]
mod app_environments;
#[path = "../../../../tooling/test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[path = "../../../../tooling/test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[path = "../../../../tooling/test-utils/harness/open_llm_gate.rs"]
mod open_llm_gate;
#[path = "../../../../tooling/test-utils/harness/custom_apps/staging_homes_fixture.rs"]
mod staging_homes_fixture;
#[path = "../../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;

mod app_function_tasks;
mod app_preflight;
mod canary_coverage;
mod frontline_app_grant;
mod llm_refused_key;
mod llm_usage;
mod oxygen_access;
mod platform_facts;
mod sandbox_companies;
mod staging_airhouse_sibling;

/// Production's custom-app usage sink (domain CA8), which in a test process,
/// with no token broker, reaches no Airhouse: usage reads answer from Postgres.
pub(crate) fn usage_sink() -> std::sync::Arc<dyn oxy_custom_apps::usage_airhouse::UsageSink> {
    oxy_server::custom_apps_usage_sink()
}

/// The ports every function host carries, as production builds them
/// (`oxy-server`'s `custom_apps_host_ports()`): the usage sink, app events,
/// the sandbox branch homes, notifications and the registered sandbox companies.
pub(crate) fn host_ports() -> oxy_custom_apps_host::host::HostPorts {
    oxy_server::custom_apps_host_ports()
}

/// The data-plane query executor the functions tests mount, over a test host
/// that drives no compiles and detached driver ports, as
/// `custom_app_functions_fixture` builds it for `oxy-api-custom-apps`' group.
pub(crate) fn query_executor()
-> std::sync::Arc<dyn oxy_surface_core::function_seam::FunctionQueryExecutor> {
    std::sync::Arc::new(
        oxy_server::surface_contexts::custom_apps::DataPlaneQueryExecutor::new(
            oxy_workspace_runtime::runtime_host::RuntimeHost::new(
                oxy_workspace_runtime::runtime_host::RuntimeHostParts {
                    compile: oxy_compile_runtime::reconcile::enqueue::compile_host(
                        std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
                    ),
                    dispatcher: crate::no_compiles::factory(),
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
            agentic_pipeline::drivers::PipelineDrivers::detached().airway,
        ),
    )
}
