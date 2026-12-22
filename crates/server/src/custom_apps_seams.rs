//! The custom-app work this composition root hands `oxy-app` through
//! [`SurfaceSeams`](crate::router::SurfaceSeams): the task kinds
//! the worker fleet runs, the process-lifetime background jobs, and the
//! `oxy migrate` and `oxy dev seed` halves. The outer `/customer-apps/{*path}`
//! mount and the function runtime for the `oxy-app` handlers that run a
//! function are built here over the driver ports instead, and called by
//! `serve` and the router assembly directly (depth agentic-4 B4b).
//!
//! The executors, the mount, the runtime and the seed are `oxy-api-custom-apps`'s;
//! the usage-retention and usage-drain jobs and the storage sweeps are in
//! `oxy-custom-apps`. What is here is the decision that a process runs each of
//! them. `oxy-app`'s router and `serve` name none of it.
//!
//! `oxy-app` refuses to start (`SurfaceSeams::require_custom_apps`) when a kind
//! or a job it needs is missing from what this module returns, so dropping an
//! entry is a boot error, never a task that queues and is never run.

use std::sync::Arc;

mod session_insights;

use crate::custom_apps_environment_seams::{
    custom_apps_env_branch_homes, custom_apps_environment_routes, custom_apps_environments_state,
    custom_apps_sandbox_token_audit,
};
use crate::router::{AppState, BackgroundSeam, TaskSeam};
use crate::surface_contexts::custom_apps::DataPlaneQueryExecutor;
use agentic_runtime::drivers::AgenticDrivers;
use axum::Router;
use axum::routing::any;
use oxy_api_custom_apps::custom_apps_usage_backfill::{self, USAGE_BACKFILL_KIND};
use oxy_api_custom_apps::custom_apps_usage_purge::{self, USAGE_PURGE_KIND};
use oxy_api_custom_apps_data::app_events::relay as app_events_relay;
use oxy_api_custom_apps_data::app_events::table_watch as app_table_watch;
use oxy_api_custom_apps_data::oltp_changes::relay as oltp_changes_relay;
use oxy_api_custom_apps_environments::custom_apps_env_branch::task as env_branch_task;
use oxy_api_custom_apps_environments::custom_apps_nonproduction::{
    staging_task, staging_task_executor,
};
use oxy_api_custom_apps_environments::custom_apps_sandboxes::{
    maintenance, migrations_task, oltp_task, teardown,
};
use oxy_api_custom_apps_serve as custom_apps_serve;
// The serve surface's doors and public state, in their own modules
// (custom-apps split C7).
pub use crate::custom_apps_domain_routes::custom_apps_domain_routes;
pub use crate::custom_apps_domain_routes::custom_apps_serve_public_state;
pub use crate::custom_apps_usage_counter::custom_apps_usage_counter;
use oxy_api_custom_apps_functions::custom_apps_functions::run_hosts::Hosts;
use oxy_compile_runtime::reconcile::env_pinner::EnvPinner;
use oxy_custom_apps::{tracking as custom_apps_tracking, usage_queue as custom_apps_usage_queue};
use oxy_custom_apps_host::host::factory::ProjectFunctionHostFactory;
use oxy_custom_apps_isolate::runtime::RoutingIsolateEngine;
use oxy_surface_core::function_seam::{FunctionQueryExecutor, FunctionRuntime};
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_surface_core::semantic_pin_seam::SemanticPinner;
use tower::ServiceBuilder;

// The fleet jobs and their claim port, in a file of their own so this one stays
// within the size limit.
#[path = "custom_apps_fleet_jobs.rs"]
mod fleet;
pub(crate) use fleet::fleet_jobs;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};

/// The task kinds a worker runs for custom apps, each with the executor that
/// runs it.
pub(crate) fn tasks() -> Vec<TaskSeam> {
    session_insights::with_tasks(vec![
        // A custom app's ask is not here: its executor starts agents through
        // the driver ports, which a seam cannot carry, so `oxy-server`
        // registers it on every driver itself (`drivers::driver_tasks`,
        // depth agentic-4 B3).
        // A custom app's automation run is not here either: its executor runs
        // its steps on the automation driver port, so `oxy-server` registers
        // it on every driver itself (`drivers::driver_tasks`, B4).
        // A scheduled or manual Oxy Function run is not here either: its
        // `ctx.airway` seeds through the airway driver port, so `oxy-server`
        // registers it on every driver itself (`drivers::driver_tasks`, B4b).
        // An org's published events relayed out of its OLTP outbox into
        // `app_events`, one delivery and `app_function` run per listener;
        // queued by a publish's nudge and by the relay sweep below.
        TaskSeam {
            kind: app_events_relay::RELAY_KIND,
            build: |deps| {
                Arc::new(app_events_relay::RelayExecutor {
                    db: deps.db.clone(),
                    queue: crate::runtime_host::task_queue(),
                })
            },
        },
        // An org's captured OLTP changes shipped from its store's change log
        // into Airhouse change tables; queued by a captured write's nudge and
        // by the relay sweep below. Production, behind the `oltp_changes` flag.
        TaskSeam {
            kind: oltp_changes_relay::RELAY_KIND,
            build: |deps| {
                Arc::new(oltp_changes_relay::RelayExecutor {
                    db: deps.db.clone(),
                    queue: crate::runtime_host::task_queue(),
                })
            },
        },
        // A watched table's changes read from DuckLake and published as
        // events; queued by a host write's nudge and by the table sweep below.
        TaskSeam {
            kind: app_table_watch::TASK_KIND,
            build: |deps| {
                Arc::new(app_table_watch::TrackExecutor {
                    db: deps.db.clone(),
                    queue: crate::runtime_host::task_queue(),
                })
            },
        },
        // Staging migrations, queued by every publish: the sibling Airhouse
        // schema and the org's OLTP staging branch, one task per store.
        TaskSeam {
            kind: staging_task::STAGING_MIGRATIONS_KIND,
            build: |deps| {
                Arc::new(staging_task_executor::StagingMigrationsExecutor {
                    db: deps.db.clone(),
                })
            },
        },
        // A build's promote checks, queued by every move that makes staging
        // serve it (`oxy_custom_apps::build_checks::queue`). The task only
        // starts the runner (one GitHub workflow dispatch): no check runs on
        // the worker. The piece is `oxy-api-custom-apps-build-checks` (CA3).
        TaskSeam {
            kind: oxy_api_custom_apps_build_checks::BUILD_CHECKS_KIND,
            build: |deps| {
                Arc::new(
                    oxy_api_custom_apps_build_checks::executor::BuildChecksExecutor {
                        db: deps.db.clone(),
                    },
                )
            },
        },
        // What follows a failed production check of a build
        // (`custom_apps_build_checks::production`): the automatic rollback
        // where the app asks for one, then the notice. Queued by the report
        // that stored the failure.
        // The rollback is the promote saga's own (`act::PlatformRollback`).
        TaskSeam {
            kind: oxy_api_custom_apps_build_checks::PRODUCTION_FAILED_KIND,
            build: |deps| {
                Arc::new(
                    oxy_api_custom_apps_build_checks::production::followup::ProductionFailedExecutor {
                        db: deps.db.clone(),
                        rollback: Arc::new(
                            oxy_api_custom_apps_publish::custom_apps_promote::act::PlatformRollback {
                                publisher: custom_apps_publisher(),
                            },
                        ),
                        notices: deps.platform_notices.clone(),
                    },
                )
            },
        },
        // The advisory notes the workspace's own model writes on a settled
        // staging attempt (`custom_apps_build_checks::ai`): queued once the
        // attempt's last verdict is stored, where the org's gate is on.
        // The summary reads the promote plan's own diff (`production_diff`).
        TaskSeam {
            kind: oxy_api_custom_apps_build_checks::BUILD_CHECKS_AI_KIND,
            build: |deps| {
                Arc::new(
                    oxy_api_custom_apps_build_checks::ai::executor::BuildChecksAiExecutor {
                        db: deps.db.clone(),
                        workspaces: crate::surface_contexts::build_checks::BuildChecksWorkspacesAdapter::port(
                            crate::runtime_host::runtime_host(),
                        ),
                        diffs: Arc::new(oxy_api_custom_apps_publish::custom_apps_promote::production_diff::PromoteProductionDiffs),
                    },
                )
            },
        },
        // A sandbox (`dev-<handle>`) torn down after a delete or an expiry.
        TaskSeam {
            kind: teardown::SANDBOX_TEARDOWN_KIND,
            build: |deps| {
                Arc::new(teardown::SandboxTeardownExecutor {
                    db: deps.db.clone(),
                    publisher: custom_apps_publisher(),
                })
            },
        },
        // A sandbox build's Airhouse migrations. A kind of its own rather than
        // a field on the staging task: a worker that does not know it fails the
        // task instead of applying a sandbox's files to staging's sibling.
        TaskSeam {
            kind: migrations_task::SANDBOX_MIGRATIONS_KIND,
            build: |deps| {
                Arc::new(migrations_task::SandboxMigrationsExecutor {
                    db: deps.db.clone(),
                })
            },
        },
        // A sandbox's own schema on the org's OLTP staging branch.
        TaskSeam {
            kind: oltp_task::SANDBOX_OLTP_KIND,
            build: |deps| {
                Arc::new(oltp_task::SandboxOltpExecutor {
                    db: deps.db.clone(),
                })
            },
        },
        // A sandbox's own OLTP branch, cut, reset and migrated (`planes.oltp`
        // `branch` or `empty`).
        TaskSeam {
            kind: env_branch_task::ENV_OLTP_BRANCH_KIND,
            build: |deps| {
                Arc::new(env_branch_task::EnvBranchExecutor {
                    db: deps.db.clone(),
                })
            },
        },
        // A workspace's custom-app usage history copied from Postgres into its
        // Airhouse, queued by the backfill sweep below. `oxy-app` queues none
        // of these, so the kind is not in `CUSTOM_APP_TASK_KINDS`.
        TaskSeam {
            kind: USAGE_BACKFILL_KIND,
            build: |deps| {
                Arc::new(custom_apps_usage_backfill::UsageBackfillExecutor {
                    db: deps.db.clone(),
                    sink: custom_apps_usage_sink(),
                })
            },
        },
        // A deleted app's usage facts deleted from its workspace's Airhouse,
        // queued in the transaction that deletes the app (and again by the
        // backfill sweep when a run failed). `oxy-app` queues none of these.
        TaskSeam {
            kind: USAGE_PURGE_KIND,
            build: |deps| {
                Arc::new(custom_apps_usage_purge::UsagePurgeExecutor {
                    db: deps.db.clone(),
                    sink: custom_apps_usage_sink(),
                })
            },
        },
    ])
}

/// The promote checks' routes (`oxy-api-custom-apps-build-checks`, domain CA3),
/// for `oxy_api_custom_apps::routes` to mount in its `/customer-apps` nest:
/// the console's four inside its guard stack, the runner's five after it,
/// lifted into the tree's state.
pub fn custom_apps_build_check_routes() -> oxy_api_custom_apps::BuildCheckRoutes {
    let (console, runner) = custom_apps_build_check_routers();
    oxy_api_custom_apps::BuildCheckRoutes {
        console: console.with_state(()),
        runner: runner.with_state(()),
    }
}

/// The same two routers, `(console, runner)`, over the piece's own state: the
/// function runtime's check-run trigger (`custom_apps_functions::StagingCheckRuns`)
/// and this process's run queue. Public so a sibling surface's tests mount
/// them as served from this one door: they may take `oxy-server` as a
/// dev-dependency, never the build-checks piece itself.
pub fn custom_apps_build_check_routers() -> (axum::Router, axum::Router) {
    let state = oxy_api_custom_apps_build_checks::BuildChecksState {
        runs: Arc::new(
            oxy_api_custom_apps_functions::custom_apps_functions::StagingCheckRuns {
                queue: crate::runtime_host::task_queue(),
            },
        ),
        queue: crate::runtime_host::run_queue(),
        task_queue: crate::runtime_host::task_queue(),
        task_reads: crate::runtime_host::task_reads(),
    };
    (
        oxy_api_custom_apps_build_checks::console_routes(state.clone()),
        oxy_api_custom_apps_build_checks::runner_routes(state),
    )
}

/// The demo seed's publisher door (`oxy_custom_apps_seed::SeedPublisher`):
/// [`custom_apps_publisher`], named by type because the seed seam's callbacks
/// are `fn` pointers. `oxy dev seed` and its integration-test fixture
/// (`dev::seed::fixture`) both pass it.
pub(crate) struct SeamPublisher;

impl oxy_custom_apps_seed::SeedPublisher for SeamPublisher {
    fn publisher() -> oxy_custom_apps::publisher::Publisher {
        custom_apps_publisher()
    }

    fn function_runs() -> Arc<dyn oxy_custom_apps_runtime::function_runs::FunctionRuns> {
        custom_apps_function_runs()
    }

    fn moves() -> Arc<dyn oxy_custom_apps_seed::SeedMoves> {
        crate::custom_apps_console_ports::custom_apps_seed_moves()
    }
}

/// `oxy-api-custom-apps`' state (domain S1): the platform database port its
/// guards read, copied out of `AppState`, the publish saga's [`custom_apps_publisher`],
/// and the function runtime's run trigger (`QueuedFunctionRuns`), which a
/// webhook delivery and the console's Run now queue through, and the console
/// port (`app_lifecycle`), and the console's port onto the OLTP change stream
/// relay (`PlatformOltpChangeStatus`). Public so a sibling surface's tests build the state the mount builds.
pub fn custom_apps_state(state: &AppState) -> oxy_api_custom_apps::CustomAppsState {
    oxy_api_custom_apps::CustomAppsState {
        platform: state.platform_db.clone(),
        publisher: custom_apps_publisher(),
        usage_sink: custom_apps_usage_sink(),
        lifecycle: crate::custom_apps_console_ports::app_lifecycle(),
        domain_routes: custom_apps_domain_routes(),
        task_queue: crate::runtime_host::task_queue(),
    }
}

/// `oxy-api-custom-apps-operate`'s state (domain S1, custom-apps split C11b):
/// the platform database port its data-flow layer reads, the function
/// runtime's run trigger (`QueuedFunctionRuns`) Run now queues through, the
/// console port (`app_lifecycle`) that stamps a publish token's run, the usage
/// sink the release read-back's Web Vitals come from, the API-token usage
/// counter the log reads charge, the OLTP change stream relay's port
/// (`PlatformOltpChangeStatus`) and the app-data browser's port
/// (`app_data_stores`). Public so the surface's tests build the state the
/// mount builds.
pub fn custom_apps_operate_state(state: &AppState) -> oxy_api_custom_apps_operate::OperateState {
    oxy_api_custom_apps_operate::OperateState {
        platform: state.platform_db.clone(),
        function_runs: custom_apps_function_runs(),
        lifecycle: crate::custom_apps_console_ports::app_lifecycle(),
        usage_sink: custom_apps_usage_sink(),
        usage_counter: custom_apps_usage_counter(),
        oltp_status: Arc::new(
            oxy_api_custom_apps_data::oltp_changes::PlatformOltpChangeStatus {
                queue: crate::runtime_host::task_queue(),
            },
        ),
        app_data: crate::custom_apps_console_ports::app_data_stores(),
        mail_intake: Arc::new(oxy_api_custom_apps_functions::mail_in::QueuedMailIntake {
            queue: crate::runtime_host::task_queue(),
        }),
    }
}

/// `oxy-api-custom-apps-launcher`'s state (domain S1, custom-apps split C11a):
/// the platform database port its org home's guards read and the tenancy
/// membership port the shell context asks, copied out of `AppState`'s own
/// fields; the usage sink the bundle SDK's events go to; and the console's verdicts
/// (`ConsoleAppVerdicts`), which the workspace app list asks. Public so the
/// surface's tests build the state the mount builds.
pub fn custom_apps_launcher_state(state: &AppState) -> oxy_api_custom_apps_launcher::LauncherState {
    oxy_api_custom_apps_launcher::LauncherState {
        platform: state.platform_db.clone(),
        tenancy: state.tenancy.clone(),
        usage_sink: custom_apps_usage_sink(),
        verdicts: crate::custom_apps_console_ports::app_verdicts(),
    }
}

/// App events, as the function host, the queued job and the decision loaders
/// reach them (`oxy_custom_apps_data::ports::AppEventsHost`, custom-apps split
/// C5-prep): the one implementation, which each of them takes from this door.
pub fn custom_apps_app_events_host() -> Arc<dyn oxy_custom_apps_data::ports::AppEventsHost> {
    Arc::new(
        oxy_api_custom_apps_data::app_events::host_port::PlatformAppEventsHost {
            queue: crate::runtime_host::task_queue(),
        },
    )
}

/// The custom-app usage sink (`oxy_custom_apps::usage_airhouse::UsageSink`,
/// domain CA8) over the workspace's Airhouse: the one implementation, which
/// the state, the drain and the backfill each take from this door.
pub fn custom_apps_usage_sink() -> Arc<dyn oxy_custom_apps::usage_airhouse::UsageSink> {
    Arc::new(oxy_api_custom_apps::usage::airhouse_usage_sink::AirhouseUsageSink::default())
}

/// The weekly custom-app usage report's pass (`oxy_api_billing::usage_report::job`),
/// run by the global driver once per iteration of its loop (`TickPass::EveryLoop`):
/// where `router::recovery` called `job::tick` inline before the move, after
/// the pass and the previews sweep, on every process that runs the driver
/// (an `all`/`ide` serve with `OXY_INPROC_GLOBAL_WORKER` on, each `oxy
/// worker`), in both modes and whatever that node claimed.
///
/// Not `TickPass::AfterSchedules`: in the cloud pass that runs only on a node
/// that claimed a workspace, and the report belongs to none — a deployment
/// with no workspace to claim would never write one. The job throttles itself
/// to once per ten minutes per process and claims its work by unique rows, so
/// every driver running it writes one report and sends one mail between them.
/// It reports nothing advanced: it logs its own outcome, as it did.
///
/// Here, not in `oxy-api-billing`, since domain CA8: the pass reads usage
/// through the custom-app usage sink, which this composition builds, behind
/// the `AppUsageReports` port (custom-apps contracts PR 4), and a tick is a
/// plain `fn` that can capture nothing. Each run takes a fresh port; a
/// throttled run returns before it reads anything.
pub(crate) fn usage_report_ticks() -> Vec<oxy_surface_core::seams::GlobalTickSeam> {
    vec![oxy_surface_core::seams::GlobalTickSeam {
        name: "usage_report",
        pass: oxy_surface_core::seams::TickPass::EveryLoop,
        tick: |deps, _now| {
            Box::pin(async move {
                let reports = crate::custom_apps_contract_ports::app_usage_reports();
                oxy_api_billing::usage_report::job::tick((deps.db, reports.as_ref())).await;
                0
            })
        },
    }]
}

/// The publish saga's carrier (`oxy_custom_apps::publisher`, domain CA3), over
/// the surface's adapters: the OLTP store's capture and the catalog installs,
/// production's pending migrations, staging's and a sandbox's queued ones,
/// the environment schedules, the event subscriptions and the event gate, and
/// the function runtime's one `ctx.env` cache (custom-apps split B7 added the
/// migrations, the queue and the gate). Built here, never defaulted: the surface's
/// state, its task executors and its seeds each take it from this door.
pub fn custom_apps_publisher() -> oxy_custom_apps::publisher::Publisher {
    use crate::custom_apps_publisher_adapters as adapters;
    oxy_custom_apps::publisher::Publisher {
        oltp: Arc::new(adapters::OltpStoreInstalls),
        migrations: Arc::new(adapters::StorePromoteMigrations),
        queued: Arc::new(adapters::TaskQueuedMigrations),
        schedules: Arc::new(adapters::EnvScheduleRows),
        events: Arc::new(adapters::EventSubscriptionRows),
        event_gate: Arc::new(adapters::ListenerEventGate),
        env_cache: Arc::new(adapters::FunctionsEnvCache),
        relation_invalidator: crate::custom_apps_read_plane::function_host_invalidator(),
        run_queue: crate::runtime_host::run_queue(),
        workspace_config: Arc::new(CompiledWorkspaceConfigAdapter(
            oxy_compile_runtime::compiled_revisions(),
        )),
        manifest_checks: Arc::new(adapters::NotificationManifestChecks),
        bundle_seed: Arc::new(adapters::ServeBundleSeed),
    }
}

/// `oxy_custom_apps::publisher::CompiledWorkspaceConfig` over the compile
/// boundary's reader (domain S2-f2a): the config of the revision a read with
/// no branch hint is pinned to, the one the serve fleet reads.
struct CompiledWorkspaceConfigAdapter(Arc<dyn oxy_compile::CompiledRevisions>);

#[async_trait::async_trait]
impl oxy_custom_apps::publisher::CompiledWorkspaceConfig for CompiledWorkspaceConfigAdapter {
    async fn compiled_workspace_config(
        &self,
        project_id: uuid::Uuid,
    ) -> Result<Option<serde_json::Value>, sea_orm::DbErr> {
        self.0.resolve_workspace_config(project_id, None).await
    }

    fn workspace_secrets(
        &self,
        project_id: uuid::Uuid,
    ) -> Result<Box<dyn oxy_config::secret_resolver::SecretResolver>, String> {
        oxy_platform::secrets::store::SecretsManager::from_database_with_env_fallback(
            oxy_platform::secrets::secret_manager::SecretManagerService::new(project_id),
        )
        .map(|secrets| Box::new(secrets) as Box<dyn oxy_config::secret_resolver::SecretResolver>)
        .map_err(|e| e.to_string())
    }
}

/// The custom-app console, the caller's own app lists and the home, on the
/// api seam. The environment planes' writes pin a semantic branch through a
/// port this root implements. The promote checks' routes are a sibling's
/// (domain CA3), and so are the publish saga's (custom-apps split C10b), both
/// mounted inside the console's nest, and the serve surface's live tail and
/// outbox (custom-apps split C7) and the notifications surface's "Test
/// notifications" (notifications contracts PR4), merged inside the console's
/// guard stack where they always were. Public as the custom-apps assembly door
/// (custom-apps split C11 prep): the harnesses that mount the console build
/// it through this, so a later cut of the surface edits no harness.
pub fn custom_apps_api_routes(state: &AppState) -> Router {
    let environments = custom_apps_environment_routes(state);
    // The launcher's own (`/me/*`, `/home/*`, the org home), out of the
    // console in custom-apps split C11a: merged beside it, under the same
    // layer, as they were inside it.
    let launcher = oxy_api_custom_apps_launcher::routes(custom_apps_launcher_state(state));
    let console = crate::custom_apps_console_ports::custom_apps_console_routes(state);
    let state = custom_apps_state(state);
    let publish =
        crate::custom_apps_console_ports::custom_apps_publish_routes(state.publisher.clone());
    oxy_api_custom_apps::routes(
        state,
        custom_apps_build_check_routes(),
        environments,
        publish,
        console,
    )
    .merge(launcher)
    .layer(axum::Extension(semantic_pinner()))
    .with_state(())
}

/// The workspace's own app list and its app and shared secrets, inside
/// `/{workspace_id}`. Public for the same reason as [`custom_apps_api_routes`].
pub fn custom_apps_workspace_routes(state: &AppState) -> Router {
    oxy_api_custom_apps_launcher::workspace_routes(custom_apps_launcher_state(state))
        .merge(oxy_api_custom_apps_environments::workspace_routes(
            custom_apps_environments_state(state),
        ))
        .with_state(())
}

/// The custom-app public tree: logs, webhooks, the shell and the bundle SDK's
/// event ingest; the staff event routes and an event's chain
/// (`oxy-api-custom-apps-data`, custom-apps split C5), merged here so the
/// `/customer-apps/{project_id}/events` route the two share holds both its
/// methods; the publish saga's OIDC exchange (`oxy-api-custom-apps-publish`,
/// custom-apps split C10b); and the serve surface's health and custom-domain
/// handoff (`oxy-api-custom-apps-serve`, custom-apps split C7); and the
/// provider webhooks that queue a function run (`oxy-api-custom-apps-functions`,
/// custom-apps split C8), over [`custom_apps_function_runs`]. Its data plane
/// and one-shot ask (`oxy-api-custom-apps-agent`, domain CA3) need the driver
/// ports: `driver_seams`. Public so the surfaces' tests drive the merged tree
/// the seam mounts.
pub fn custom_apps_public_routes(state: &AppState) -> Router {
    oxy_api_custom_apps::public_routes(custom_apps_state(state))
        .with_state(())
        // The shell context, its mode, the debug snapshot and the bundle
        // SDK's event ingest (`oxy-api-custom-apps-launcher`, custom-apps split
        // C11a); its `POST /customer-apps/{project_id}/events` and data's
        // `GET` on the same path merge into one route here.
        .merge(
            oxy_api_custom_apps_launcher::public_routes(custom_apps_launcher_state(state))
                .with_state(()),
        )
        // The operator log reads (custom-apps split C11b).
        .merge(oxy_api_custom_apps_operate::public_routes(
            custom_apps_operate_state(state),
        ))
        .merge(oxy_api_custom_apps_data::public_routes(
            crate::runtime_host::task_queue(),
        ))
        .merge(crate::custom_apps_console_ports::custom_apps_publish_public_routes())
        .merge(
            oxy_api_custom_apps_serve::public_routes(custom_apps_serve_public_state(state))
                .with_state(()),
        )
        .merge(oxy_api_custom_apps_functions::public_routes(
            custom_apps_function_runs(),
        ))
}

/// What a webhook delivery, the console's Run now and every other caller
/// queue a function run through (`oxy_custom_apps_runtime::function_runs::
/// FunctionRuns`, custom-apps split B4): the one adapter, the functions
/// surface's `QueuedFunctionRuns`.
pub fn custom_apps_function_runs() -> Arc<dyn oxy_custom_apps_runtime::function_runs::FunctionRuns>
{
    Arc::new(
        oxy_api_custom_apps_functions::custom_apps_functions::QueuedFunctionRuns {
            queue: crate::runtime_host::task_queue(),
        },
    )
}

/// What the custom-app api tree ([`custom_apps_api_routes`]) declares: the
/// console's, the lists' and the home's. The assembly door's roles, which
/// `surface_seams` chains and the harnesses read (custom-apps split C11 prep).
pub fn custom_apps_route_roles()
-> impl Iterator<Item = &'static oxy_shared::fleet_role::RouteRoleDecl> {
    oxy_api_custom_apps::route_roles()
        .iter()
        .chain(oxy_api_custom_apps_launcher::route_roles())
}

/// What the custom-app workspace tree ([`custom_apps_workspace_routes`])
/// declares: each piece's routes, in the order the tree merges them.
pub fn custom_apps_workspace_route_roles()
-> impl Iterator<Item = &'static oxy_shared::fleet_role::RouteRoleDecl> {
    oxy_api_custom_apps_launcher::workspace_route_roles()
        .iter()
        .chain(oxy_api_custom_apps_environments::workspace_route_roles())
}

/// What the custom-app public tree ([`custom_apps_public_routes`]) declares:
/// each piece's routes, in the order the tree merges them. Public as the
/// assembly door's roles, beside [`custom_apps_route_roles`].
pub fn custom_apps_public_route_roles()
-> impl Iterator<Item = &'static oxy_shared::fleet_role::RouteRoleDecl> {
    oxy_api_custom_apps::public_route_roles()
        .iter()
        .chain(oxy_api_custom_apps_launcher::public_route_roles())
        .chain(oxy_api_custom_apps_operate::public_route_roles())
        .chain(oxy_api_custom_apps_data::public_route_roles())
        .chain(crate::custom_apps_console_ports::custom_apps_publish_public_route_roles())
        .chain(oxy_api_custom_apps_serve::public_route_roles())
        .chain(oxy_api_custom_apps_functions::public_route_roles())
}

/// The staff console's CI publish tokens, behind `PlatformApps`. Public for the
/// same reason as [`custom_apps_api_routes`].
pub fn custom_apps_admin_sections(state: &AppState) -> Vec<oxy_surface_core::seams::AdminSection> {
    oxy_api_custom_apps::admin_sections(custom_apps_state(state))
}

/// Runs a function request for the `oxy-app` handlers that do on a person's
/// behalf (a notification's function action). Built by the router assembly
/// over the process's driver ports (`router::entry`, depth agentic-4 B4b),
/// and layered onto the API tree as an `Extension` there.
///
/// `preagg` is the Layer-1 preagg cache the API router owns (`AppState`'s): a
/// function's host is built with it.
pub(crate) fn function_runtime(
    drivers: &AgenticDrivers,
    preagg: PreaggCacheCtx,
) -> Arc<dyn FunctionRuntime> {
    Arc::new(oxy_api_custom_apps_serve::function_request::Runtime::new(
        crate::runtime_host::compile_host(),
        oxy_compile_runtime::compiled_revisions(),
        custom_apps_function_relay(),
        custom_apps_function_invoker(custom_apps_function_hosts(query_executor(drivers), preagg)),
        custom_apps_usage_counter(),
    ))
}

/// What runs a function call the serve route placed on this pod: the host
/// (`oxy_api_custom_apps_serve::function_request::FunctionInvoker`,
/// custom-apps split B5), building each run's host through `hosts`.
pub fn custom_apps_function_invoker(
    hosts: Hosts,
) -> Arc<dyn oxy_api_custom_apps_serve::function_request::FunctionInvoker> {
    Arc::new(crate::function_invoker::HostFunctionInvoker::new(hosts))
}

/// What a function run builds its host through: the one
/// `FunctionHostFactory` (`ProjectFunctionHostFactory`), over `query_exec`,
/// this binary's host ports and `preagg`, the Layer-1 preagg cache a run's
/// `ctx.semantic` resolves rollups through; the one `IsolateEngine`
/// (`RoutingIsolateEngine`: a sandbox child for an org the `fn_sandbox` flag
/// serves `on`, this process's warm pool otherwise) it runs on; and the
/// sandbox branch homes a run's
/// policy is decided against (custom-apps functions split F3, F3b).
pub fn custom_apps_function_hosts(
    query_exec: Arc<dyn FunctionQueryExecutor>,
    preagg: PreaggCacheCtx,
) -> Hosts {
    Hosts {
        factory: ProjectFunctionHostFactory::port(query_exec, custom_apps_host_ports(), preagg),
        engine: RoutingIsolateEngine::port(crate::workspace_ports::feature_flags()),
        env_homes: custom_apps_env_branch_homes(),
    }
}

/// The ports every function host carries, each this binary's one adapter:
/// the usage sink, app events, the sandbox branch homes, notifications and
/// the registered sandbox companies, the workspace's model for `ctx.llm` and
/// the call gate its calls pass (`oxy_custom_apps_host::host::HostPorts`).
pub fn custom_apps_host_ports() -> oxy_custom_apps_host::host::HostPorts {
    oxy_custom_apps_host::host::HostPorts {
        usage_sink: custom_apps_usage_sink(),
        app_events: custom_apps_app_events_host(),
        env_homes: custom_apps_env_branch_homes(),
        notifications: crate::notifications_ports::app_notifications(),
        sandbox_companies:
            crate::surface_contexts::custom_apps_functions::SandboxCompaniesAdapter::port(),
        llm: crate::surface_contexts::custom_apps_functions::FunctionLlmAdapter::port(
            crate::runtime_host::runtime_host(),
        ),
        llm_gates: crate::llm_call_gate::PgLlmCallGates::port(),
    }
}

/// The relay a function invocation this pod cannot run takes to the Factory
/// (`oxy_api_custom_apps_serve::function_relay`, domain S2-j), over this
/// binary's `ide_proxy`.
pub fn custom_apps_function_relay()
-> Arc<dyn oxy_api_custom_apps_serve::function_relay::FunctionRelay> {
    Arc::new(crate::function_relay::IdeProxyFunctionRelay)
}

/// The shared data-plane query executor, as the trait object the function
/// module takes, its contexts carrying this binary's host ports (depth E3) and
/// the airway driver port a function's `ctx.airway` seeds through (B4b).
pub(crate) fn query_executor(drivers: &AgenticDrivers) -> Arc<dyn FunctionQueryExecutor> {
    Arc::new(DataPlaneQueryExecutor::new(
        crate::runtime_host::runtime_host(),
        drivers.airway.clone(),
    ))
}

/// Opens a decision run's module on its own V8 isolate; its loaders read
/// through the shared data-plane query executor, as a function does.
pub(crate) fn decision_host(
    drivers: &AgenticDrivers,
) -> Arc<dyn oxy_surface_core::decision_seam::DecisionModuleHost> {
    // A decision module's loaders read with no rollup cache
    // (`FunctionHostFactory::decision_loader`), whatever the factory holds.
    crate::custom_apps_function_runtime::decision_host(
        custom_apps_function_hosts(query_executor(drivers), PreaggCacheCtx::default()).factory,
    )
}

/// The pin a planes write calls to point an environment's semantic plane at a
/// workspace branch (`PUT …/planes`, `POST …/environments`). The routes are
/// `oxy-api-custom-apps`'s and cannot name `oxy-app`, which holds the branch
/// lookup, the compile and the pin columns; they find this on the request as an
/// `Extension`, and answer `503` to a `branch:` choice when it is missing.
pub(crate) fn semantic_pinner() -> Arc<dyn SemanticPinner> {
    Arc::new(EnvPinner {
        queue: crate::runtime_host::task_queue(),
    })
}

/// What `oxy migrate` prints after the migrations: the functions preflight.
pub(crate) fn post_migrate() -> crate::router::MigrateReport {
    |build| {
        Box::pin(
            oxy_api_custom_apps_functions::custom_apps_functions::preflight::run(
                build,
                oxy_compile_runtime::compiled_revisions(),
            ),
        )
    }
}

/// The jobs a serve process starts once and leaves running for custom apps.
pub(crate) fn background() -> Vec<BackgroundSeam> {
    vec![
        // Expire sandboxes idle past their TTL and queue again the teardowns
        // that did not finish. Only writes rows; two replicas sweeping at once
        // is harmless.
        BackgroundSeam {
            name: "custom_app_sandbox_maintenance",
            start: |_| {
                maintenance::spawn(
                    maintenance::MaintenanceConfig::from_env(),
                    custom_apps_sandbox_token_audit(),
                    crate::runtime_host::task_queue(),
                );
                None
            },
        },
        // The 90-day retention sweep for page-view and event rows, and with it
        // the prunes of function call traces and function invocations. The
        // notification delivery ledger's prune rides the same tick: the loop is
        // custom apps', the table is notifications', so it is handed in here.
        BackgroundSeam {
            name: "custom_app_tracking_retention",
            start: |_| {
                let boot = oxy_surface_core::config::BootConfig::current();
                let delivery_days = boot.notification_delivery_retention_days;
                custom_apps_tracking::spawn_retention_cleanup(
                    Arc::new(oxy_platform::ProcessPlatformDb),
                    boot.app_invocation_retention_days,
                    vec![custom_apps_tracking::GuestPrune {
                        what: "notification deliveries past their retention window",
                        pass: Box::new(move |db| {
                            Box::pin(async move {
                                oxy_api_notifications::delivery_retention::prune_expired(
                                    &db,
                                    delivery_days,
                                )
                                .await
                            })
                        }),
                    }],
                );
                None
            },
        },
        // The one task that batch-inserts the usage rows the serve path
        // `try_send`s onto a bounded queue. It flushes this process's memory
        // once more on shutdown, so its handle is returned: the router
        // registers it as a shutdown hook.
        BackgroundSeam {
            name: "custom_app_usage_drain",
            start: |deps| {
                Some(custom_apps_usage_queue::spawn_usage_drain(
                    deps.shutdown.clone(),
                    Arc::new(oxy_platform::ProcessPlatformDb),
                    (
                        custom_apps_usage_sink(),
                        Arc::new(oxy_api_custom_apps::custom_apps_usage_queue::AuthViewRoles),
                    ),
                    oxy_telemetry::sentry_filter::custom_app_hub(),
                ))
            },
        },
        // The custom-app log tail's listener rides the task router's connection
        // settings, for the same reason chat's does. Installed, not started: the
        // connection opens on this process's first tail, and most processes never
        // hold one.
        BackgroundSeam {
            name: "custom_app_tail_listener",
            start: |deps| {
                use crate::listener::{
                    listener_factory_from_env, listener_tls_verification_from_env,
                };
                match (
                    listener_factory_from_env(),
                    listener_tls_verification_from_env(),
                ) {
                    (Ok(factory), Ok(tls)) => {
                        oxy_api_custom_apps_serve::custom_apps_tail::listener::install(
                            factory,
                            tls,
                            deps.shutdown.clone(),
                        )
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        tracing::warn!(error = %e, "custom-app log tail listener not installed")
                    }
                }
                None
            },
        },
        // The read plane's listener, opened at boot (rule 13).
        crate::custom_apps_read_plane::listener_seam(),
        // The sending half of the app resolution cache's fan-out: a publish,
        // pause or rename here reaches the other servers in about a second.
        crate::custom_apps_read_plane::app_cache_broadcast_seam(),
        // The automation runs' TTL sweep: terminal rows out after a day, a
        // cross-replica cancel reconciled, a row its driver abandoned closed.
        // Every replica runs it, as it did inside `api_router` (idempotent
        // update-many and delete-many every 10 minutes).
        BackgroundSeam {
            name: "custom_app_automation_run_sweep",
            start: |deps| {
                oxy_api_custom_apps_agent::automation_run::spawn_periodic_sweep(
                    deps.db.clone(),
                    crate::surface_contexts::custom_apps_agent_preview_runs::EnvironmentPreviewRunsAdapter::port(
                        crate::runtime_host::run_queue(),
                    ),
                    deps.shutdown.clone(),
                );
                None
            },
        },
        // The queue's copy of each app's function pauses, brought back to the
        // apps' maps once a minute: a write a build without the mirror served
        // (a rolling deploy, a revert) would otherwise hold a resumed
        // function's queued runs with no end. Idempotent; every replica runs it.
        BackgroundSeam {
            name: "custom_app_function_hold_reconcile",
            start: |deps| {
                crate::drivers::function_hold_reconcile::spawn(
                    deps.db.clone(),
                    deps.shutdown.clone(),
                );
                None
            },
        },
        // Resolve the function concurrency ceilings and the isolate heap limit at
        // boot, so their gauges read the limit and not 0 until a first call.
        BackgroundSeam {
            name: "custom_app_function_limits",
            start: |_| {
                crate::custom_apps_function_runtime::resolve_limits_at_boot();
                None
            },
        },
    ]
}

/// The custom-app mount's compression policy: `DefaultPredicate` (no streams,
/// no already-encoded bodies, no tiny ones) minus `text/html`, whose brotli form
/// is memoised per build and served by the handler itself.
pub(crate) fn custom_app_compression() -> CompressionLayer<impl Predicate> {
    CompressionLayer::new()
        .compress_when(DefaultPredicate::new().and(NotForContentType::const_new("text/html")))
}

/// The browser-facing `/customer-apps/{*path}` route that `serve` mounts at the
/// top level of the outer router, with the layers a custom app's requests need.
///
/// `preagg_ctx` is the Layer-1 preagg cache the API router owns: this route is
/// mounted outside it and so has no `AppState` to read it from. `drivers` are
/// the process's driver ports, which a function's `ctx.airway` seeds through
/// (`query_executor`). Called by `serve` itself since depth agentic-4 B4b (a
/// `SurfaceSeams::outer` function before, built before the drivers existed),
/// so a serve process cannot start without it; the route, its layers and its
/// state are otherwise unchanged.
pub(crate) fn outer(preagg_ctx: PreaggCacheCtx, drivers: &AgenticDrivers) -> Router {
    Router::new()
        // Customer-app subpath bundle serving. Mounted at the top level (NOT
        // under /api) because the URL is browser-facing and must redirect to
        // /login on auth failure rather than return 401. The handler
        // authenticates inline and serves the bundle from disk OR (for
        // remote-hosted source) reverse-proxies to the upstream — so we
        // accept every method (POST form submits, Next.js Server Actions,
        // bundle-internal `/api/*` fetches), not just GET.
        //
        // 32 MiB body ceiling to match the proxy's in-handler cap; without
        // this layer axum's 2 MiB default rejects larger requests long
        // before the proxy sees them.
        .route(
            "/customer-apps/{*path}",
            // brotli/gzip for bundle bytes. DefaultPredicate skips
            // text/event-stream (the /fn SSE stream) and already-encoded
            // bodies (the V0 proxy), so streaming is unaffected. `text/html`
            // is excluded: the serve path memoises a brotli copy of each
            // rendered document (`custom_apps_html_cache`) instead of
            // re-compressing it per navigation.
            any(custom_apps_serve::serve_dispatch).layer(
                ServiceBuilder::new()
                    .layer(axum::extract::DefaultBodyLimit::max(32 * 1024 * 1024))
                    .layer(custom_app_compression())
                    // BENEATH compression, not only on the outer router: by the
                    // time a response climbs past `CompressionLayer` its body is
                    // gzip/br with no exact size, and `record_error_body` skips
                    // anything without one — so the outer mount can never see a
                    // custom-app error body over 32 bytes. The request span is
                    // still current here (the trace layer wraps routing).
                    .layer(axum::middleware::from_fn(
                        oxy_telemetry::http_trace::record_error_body,
                    )),
            ),
        )
        // The compile host an invocation on a workspace with nothing promoted
        // asks for its lazy compile through, the revision resolver, the relay
        // to the Factory and the function host (over the shared data plane and
        // the Layer-1 preagg cache the API router owns), as
        // required router state: a mount without any of them does not compile.
        // `custom_apps_functions` runs `ctx.query` through the trait without
        // importing `data_plane::query`, and a function's `ctx.semantic`
        // compiles through the same rollup-aware path as
        // `/api/projects/{id}/semantic-query`.
        .with_state(custom_apps_serve::ServeState::new(
            custom_apps_serve::ServeParts {
                compile: crate::runtime_host::compile_host(),
                revisions: oxy_compile_runtime::compiled_revisions(),
                relay: custom_apps_function_relay(),
                invoker: custom_apps_function_invoker(custom_apps_function_hosts(
                    query_executor(drivers),
                    preagg_ctx,
                )),
                usage_counter: custom_apps_usage_counter(),
            },
        ))
}

#[cfg(test)]
#[path = "custom_apps_seams_tests.rs"]
mod tests;
