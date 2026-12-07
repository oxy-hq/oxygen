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

use crate::router::{AppState, BackgroundSeam, FleetJobSeam, TaskSeam};
use crate::surface_contexts::custom_apps::DataPlaneQueryExecutor;
use agentic_runtime::drivers::AgenticDrivers;
use axum::Router;
use axum::routing::any;
use oxy_api_custom_apps::catalog_installs::sweep as catalog_installs_sweep;
use oxy_api_custom_apps::custom_apps_env_branch::task as env_branch_task;
use oxy_api_custom_apps::custom_apps_nonproduction::{staging_task, staging_task_executor};
use oxy_api_custom_apps::custom_apps_sandboxes::{
    maintenance, migrations_task, oltp_task, teardown,
};
use oxy_api_custom_apps::custom_apps_usage_backfill::{self, USAGE_BACKFILL_KIND};
use oxy_api_custom_apps::custom_apps_usage_purge::{self, USAGE_PURGE_KIND};
use oxy_api_custom_apps::serve as custom_apps_serve;
use oxy_api_custom_apps_data::app_events::relay as app_events_relay;
use oxy_api_custom_apps_data::app_events::retention as app_events_retention;
use oxy_api_custom_apps_data::app_events::table_watch as app_table_watch;
use oxy_api_custom_apps_data::oltp_changes::relay as oltp_changes_relay;
use oxy_api_custom_apps_data::oltp_changes::relay::sweep as oltp_changes_sweep;
use oxy_compile_runtime::reconcile::env_pinner::EnvPinner;
use oxy_custom_apps::storage::{retention, sweeper};
use oxy_custom_apps::{tracking as custom_apps_tracking, usage_queue as custom_apps_usage_queue};
use oxy_surface_core::function_seam::{FunctionQueryExecutor, FunctionRuntime};
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_surface_core::semantic_pin_seam::SemanticPinner;
use tower::ServiceBuilder;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};

/// The task kinds a worker runs for custom apps, each with the executor that
/// runs it.
pub(crate) fn tasks() -> Vec<TaskSeam> {
    vec![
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
    ]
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
        runs: Arc::new(oxy_api_custom_apps::custom_apps_functions::StagingCheckRuns),
        queue: crate::runtime_host::run_queue(),
    };
    (
        oxy_api_custom_apps_build_checks::console_routes(state.clone()),
        oxy_api_custom_apps_build_checks::runner_routes(state),
    )
}

/// The demo seed's publisher door (`oxy_api_custom_apps::seed::SeedPublisher`):
/// [`custom_apps_publisher`], named by type because the seed seam's callbacks
/// are `fn` pointers. `oxy dev seed` and its integration-test fixture
/// (`dev::seed::fixture`) both pass it.
pub(crate) struct SeamPublisher;

impl oxy_api_custom_apps::seed::SeedPublisher for SeamPublisher {
    fn publisher() -> oxy_custom_apps::publisher::Publisher {
        custom_apps_publisher()
    }

    fn function_runs() -> Arc<dyn oxy_custom_apps_runtime::function_runs::FunctionRuns> {
        Arc::new(oxy_api_custom_apps::custom_apps_functions::QueuedFunctionRuns)
    }

    fn moves() -> Arc<dyn oxy_api_custom_apps::seed::SeedMoves> {
        crate::custom_apps_console_ports::custom_apps_seed_moves()
    }
}

/// `oxy-api-custom-apps`' state (domain S1): the platform database port its
/// guards read, the tenancy membership port the shell context asks, and the
/// Layer-1 preagg cache a home widget's function compiles through, copied out
/// of `AppState`'s own fields, the publish saga's [`custom_apps_publisher`],
/// and the function runtime's run trigger (`QueuedFunctionRuns`), which a
/// webhook delivery and the console's Run now queue through, and the console
/// port (`app_lifecycle`), and the console's port onto the OLTP change stream
/// relay (`PlatformOltpChangeStatus`). Public so a sibling surface's tests build the state the mount builds.
pub fn custom_apps_state(state: &AppState) -> oxy_api_custom_apps::CustomAppsState {
    oxy_api_custom_apps::CustomAppsState {
        platform: state.platform_db.clone(),
        tenancy: state.tenancy.clone(),
        preagg: PreaggCacheCtx {
            cache: state.preagg_cache.clone(),
            renewal_threshold_secs: state.preagg_renewal_threshold_secs,
        },
        publisher: custom_apps_publisher(),
        usage_sink: custom_apps_usage_sink(),
        function_runs: Arc::new(oxy_api_custom_apps::custom_apps_functions::QueuedFunctionRuns),
        lifecycle: crate::custom_apps_console_ports::app_lifecycle(),
        domain_routes: custom_apps_domain_routes(),
        usage_counter: custom_apps_usage_counter(),
        oltp_status: Arc::new(oxy_api_custom_apps_data::oltp_changes::PlatformOltpChangeStatus),
        env_homes: custom_apps_env_branch_homes(),
    }
}

/// The custom-domain routing port (`oxy_custom_apps::custom_domains::
/// DomainRoutes`) over the host dispatch: the one implementation, which the
/// console's domain writes and the serve surface's sign-in handoff each take
/// from this door (custom-apps split C7-prep).
pub fn custom_apps_domain_routes() -> Arc<dyn oxy_custom_apps::custom_domains::DomainRoutes> {
    Arc::new(crate::custom_apps_domain_routes::HostDispatchDomainRoutes)
}

/// The API-token usage count on the routes that authenticate inline
/// (`oxy_custom_apps::usage_probe::UsageCounter`) over `oxy-authn`'s usage
/// accumulator: the one implementation, which the function route and the log
/// reads each take from this door (custom-apps split C7-prep).
pub fn custom_apps_usage_counter() -> Arc<dyn oxy_custom_apps::usage_probe::UsageCounter> {
    Arc::new(crate::custom_apps_usage_counter::AuthnUsageCounter)
}

/// App events, as the function host, the queued job and the decision loaders
/// reach them (`oxy_custom_apps_data::ports::AppEventsHost`, custom-apps split
/// C5-prep): the one implementation, which each of them takes from this door.
pub fn custom_apps_app_events_host() -> Arc<dyn oxy_custom_apps_data::ports::AppEventsHost> {
    Arc::new(oxy_api_custom_apps_data::app_events::host_port::PlatformAppEventsHost)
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
/// through the custom-app usage sink, which this composition builds, and a
/// tick is a plain `fn` that can capture nothing. Each run takes a fresh
/// sink; a throttled run returns before it reads anything.
pub(crate) fn usage_report_ticks() -> Vec<oxy_surface_core::seams::GlobalTickSeam> {
    vec![oxy_surface_core::seams::GlobalTickSeam {
        name: "usage_report",
        pass: oxy_surface_core::seams::TickPass::EveryLoop,
        tick: |db, _now| {
            Box::pin(async move {
                let sink = custom_apps_usage_sink();
                oxy_api_billing::usage_report::job::tick((db, sink.as_ref())).await;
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
/// port this root implements, and the console's "Test notifications" reads an
/// app's kinds through a port the notifications surface implements (a surface
/// may not depend on another). The promote checks' routes are a sibling's
/// (domain CA3), and so are the publish saga's (custom-apps split C10b), both
/// mounted inside the console's nest.
pub(crate) fn custom_apps_api_routes(state: &AppState) -> Router {
    let state = custom_apps_state(state);
    let publish =
        crate::custom_apps_console_ports::custom_apps_publish_routes(state.publisher.clone());
    oxy_api_custom_apps::routes(state, custom_apps_build_check_routes(), publish)
        .layer(axum::Extension(semantic_pinner()))
        .layer(axum::Extension(oxy_api_notifications::live_kinds()))
        .with_state(())
}

/// The workspace's own app list and its app and shared secrets, inside
/// `/{workspace_id}`.
pub(crate) fn custom_apps_workspace_routes(state: &AppState) -> Router {
    oxy_api_custom_apps::workspace_routes(custom_apps_state(state)).with_state(())
}

/// The custom-app public tree: health, logs, webhooks, the shell and the
/// bundle SDK's event ingest, and the staff event routes and an event's chain
/// (`oxy-api-custom-apps-data`, custom-apps split C5), merged here so the
/// `/customer-apps/{project_id}/events` route the two share holds both its
/// methods, and the publish saga's OIDC exchange (`oxy-api-custom-apps-publish`,
/// custom-apps split C10b). Its data plane and one-shot ask
/// (`oxy-api-custom-apps-agent`, domain CA3) need the driver ports:
/// `driver_seams`. Public so the surfaces' tests drive the merged tree the seam
/// mounts.
pub fn custom_apps_public_routes(state: &AppState) -> Router {
    oxy_api_custom_apps::public_routes(custom_apps_state(state))
        .with_state(())
        .merge(oxy_api_custom_apps_data::public_routes())
        .merge(crate::custom_apps_console_ports::custom_apps_publish_public_routes())
}

/// The staff console's CI publish tokens, behind `PlatformApps`.
pub(crate) fn custom_apps_admin_sections(
    state: &AppState,
) -> Vec<oxy_surface_core::seams::AdminSection> {
    oxy_api_custom_apps::admin_sections(custom_apps_state(state))
}

/// Runs a function request for the `oxy-app` handlers that do on a person's
/// behalf (a notification's function action). Built by the router assembly
/// over the process's driver ports (`router::entry`, depth agentic-4 B4b),
/// and layered onto the API tree as an `Extension` there.
pub(crate) fn function_runtime(drivers: &AgenticDrivers) -> Arc<dyn FunctionRuntime> {
    Arc::new(oxy_api_custom_apps::serve::function_request::Runtime::new(
        crate::runtime_host::compile_host(),
        oxy_compile_runtime::compiled_revisions(),
        custom_apps_function_relay(),
        custom_apps_function_invoker(query_executor(drivers)),
        custom_apps_usage_counter(),
    ))
}

/// What runs a function call the serve route placed on this pod: the host
/// (`oxy_api_custom_apps::serve::function_request::FunctionInvoker`,
/// custom-apps split B5), over `query_exec` and this binary's usage sink.
pub fn custom_apps_function_invoker(
    query_exec: Arc<dyn FunctionQueryExecutor>,
) -> Arc<dyn oxy_api_custom_apps::serve::function_request::FunctionInvoker> {
    Arc::new(crate::function_invoker::HostFunctionInvoker::new(
        query_exec,
        custom_apps_usage_sink(),
        custom_apps_app_events_host(),
        custom_apps_env_branch_homes(),
    ))
}

/// Where the function gate reads a sandbox's own OLTP branch from
/// (`oxy_custom_apps_runtime::env_policy::EnvBranchHomes`, custom-apps split
/// C6-prep): the environment branches' own reading.
pub fn custom_apps_env_branch_homes() -> Arc<dyn oxy_custom_apps_runtime::env_policy::EnvBranchHomes>
{
    Arc::new(OltpEnvBranchHomes)
}

/// What the sandboxes' maintenance sweep records an ended token's event
/// through (`oxy_custom_apps::sandbox_token_audit::SandboxTokenAudit`,
/// custom-apps split C6-prep): the identity domain's token lifecycle.
pub fn custom_apps_sandbox_token_audit()
-> Arc<dyn oxy_custom_apps::sandbox_token_audit::SandboxTokenAudit> {
    Arc::new(LifecycleSandboxTokenAudit)
}

/// [`custom_apps_sandbox_token_audit`]' one implementation: forwards to
/// `oxy_identity::token_lifecycle::sandboxes_queued::record`, the one writer of
/// `token.expired_sandboxes_queued`.
struct LifecycleSandboxTokenAudit;

#[async_trait::async_trait]
impl oxy_custom_apps::sandbox_token_audit::SandboxTokenAudit for LifecycleSandboxTokenAudit {
    async fn record_queued(
        &self,
        txn: &sea_orm::DatabaseTransaction,
        sink: &dyn entity::audit_sink::AuditSink,
        token: &entity::api_tokens::Model,
        ended_at: chrono::DateTime<chrono::Utc>,
        queued: &[oxy_custom_apps::sandbox_token_audit::QueuedTeardown],
    ) -> Result<(), oxy_shared::errors::OxyError> {
        use oxy_identity::token_lifecycle::sandboxes_queued::{self, QueuedSandbox};
        let named: Vec<QueuedSandbox> = queued
            .iter()
            .map(|sandbox| QueuedSandbox {
                org_id: sandbox.org_id,
                app_id: sandbox.app_id,
                environment: sandbox.environment.clone(),
                run_id: sandbox.run_id.clone(),
            })
            .collect();
        sandboxes_queued::record(txn, sink, token, ended_at, &named).await
    }
}

/// [`custom_apps_env_branch_homes`]' one implementation: forwards to
/// `custom_apps_env_branch::home::home_for`, so the gate admits a run to the
/// same home it always did.
struct OltpEnvBranchHomes;

#[async_trait::async_trait]
impl oxy_custom_apps_runtime::env_policy::EnvBranchHomes for OltpEnvBranchHomes {
    async fn home_for(
        &self,
        db: &sea_orm::DatabaseConnection,
        app: &entity::apps::Model,
        environment: &oxy_shared::custom_app_environment::AppEnvironment,
        mode: oxy_shared::custom_apps_planes::OltpMode,
    ) -> Result<oxy_custom_apps_runtime::env_policy::OltpHome, sea_orm::DbErr> {
        oxy_api_custom_apps::custom_apps_env_branch::home::home_for(db, app, environment, mode)
            .await
    }
}

/// The relay a function invocation this pod cannot run takes to the Factory
/// (`oxy_api_custom_apps::serve::function_relay`, domain S2-j), over this
/// binary's `ide_proxy`.
pub fn custom_apps_function_relay()
-> Arc<dyn oxy_api_custom_apps::serve::function_relay::FunctionRelay> {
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
) -> Option<Arc<dyn oxy_surface_core::decision_seam::DecisionModuleHost>> {
    oxy_api_custom_apps::function_runtime::decision_host(
        query_executor(drivers),
        custom_apps_usage_sink(),
        custom_apps_app_events_host(),
        custom_apps_env_branch_homes(),
    )
}

/// The pin a planes write calls to point an environment's semantic plane at a
/// workspace branch (`PUT …/planes`, `POST …/environments`). The routes are
/// `oxy-api-custom-apps`'s and cannot name `oxy-app`, which holds the branch
/// lookup, the compile and the pin columns; they find this on the request as an
/// `Extension`, and answer `503` to a `branch:` choice when it is missing.
pub(crate) fn semantic_pinner() -> Arc<dyn SemanticPinner> {
    Arc::new(EnvPinner)
}

/// What `oxy migrate` prints after the migrations: the functions preflight.
#[cfg(feature = "custom-app-functions")]
pub(crate) fn post_migrate() -> crate::router::MigrateReport {
    |build| {
        Box::pin(oxy_api_custom_apps::custom_apps_functions::preflight::run(
            build,
            oxy_compile_runtime::compiled_revisions(),
        ))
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
                );
                None
            },
        },
        // The 90-day retention sweep for page-view and event rows.
        BackgroundSeam {
            name: "custom_app_tracking_retention",
            start: |_| {
                custom_apps_tracking::spawn_retention_cleanup(Arc::new(
                    oxy_platform::ProcessPlatformDb,
                ));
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
                        oxy_api_custom_apps::custom_apps_tail::listener::install(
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
        // The automation runs' TTL sweep: terminal rows out after a day, a
        // cross-replica cancel reconciled, a row its driver abandoned closed.
        // Every replica runs it, as it did inside `api_router` (idempotent
        // update-many and delete-many every 10 minutes).
        BackgroundSeam {
            name: "custom_app_automation_run_sweep",
            start: |deps| {
                oxy_api_custom_apps_agent::automation_run::spawn_periodic_sweep(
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
                oxy_api_custom_apps::function_runtime::resolve_limits_at_boot();
                None
            },
        },
    ]
}

/// The storage jobs' fleet claims (`oxy_custom_apps::storage::fleet_claims`,
/// domain CA6) over `oxy_host_dispatch::fleet_claim` and `fleet_job_claims`:
/// the port's one implementation.
pub(crate) struct FleetClaimRows;

#[async_trait::async_trait]
impl oxy_custom_apps::storage::fleet_claims::FleetClaims for FleetClaimRows {
    async fn claim_once(
        &self,
        db: &sea_orm::DatabaseConnection,
        job: &str,
        key: &str,
    ) -> Result<bool, sea_orm::DbErr> {
        oxy_host_dispatch::fleet_claim::claim_once(db, job, key).await
    }

    async fn run_claimed(
        &self,
        (db, shutdown): (
            sea_orm::DatabaseConnection,
            tokio_util::sync::CancellationToken,
        ),
        job: &'static str,
        interval: std::time::Duration,
        pass: Box<dyn FnMut() -> oxy_custom_apps::storage::fleet_claims::Pass + Send>,
    ) {
        oxy_host_dispatch::fleet_claim::run_claimed(
            db,
            job,
            interval,
            shutdown.cancelled_owned(),
            pass,
        )
        .await
    }
}

/// The custom-app jobs whose answer is global rather than per replica. Every
/// process that runs singleton work starts them — each `oxy worker`, and an
/// `all`/`ide` serve — and each claims its interval in `fleet_job_claims`, so
/// the fleet runs it once per interval (`crate::drivers::fleet_jobs`).
pub(crate) fn fleet_jobs() -> Vec<FleetJobSeam> {
    vec![
        // Verify that the asset bucket enforces the TTL classes this binary
        // stamps on objects: once per build across the fleet.
        FleetJobSeam {
            name: "custom_app_asset_lifecycle_verify",
            start: |deps| {
                retention::spawn_lifecycle_verify(
                    (deps.db.clone(), crate::BUILD_COMMIT),
                    Arc::new(FleetClaimRows),
                )
            },
        },
        // Re-measure each app's asset silo into `app_storage_usage`. Claimed per
        // interval, or every replica would multiply the S3 LIST cost.
        FleetJobSeam {
            name: "custom_app_storage_sweeper",
            start: |deps| {
                sweeper::spawn_periodic_sweep(
                    (deps.db.clone(), deps.shutdown.clone()),
                    Arc::new(FleetClaimRows),
                )
            },
        },
        // Queue the usage backfill for each workspace that has an Airhouse and
        // is not yet marked finished. Claimed per interval: two replicas
        // sweeping would only race to queue the same tasks.
        FleetJobSeam {
            name: "custom_app_usage_backfill_sweep",
            start: |deps| {
                custom_apps_usage_backfill::spawn_sweep(deps.db.clone(), deps.shutdown.clone())
            },
        },
        // Queue a relay for every org whose events outbox has a row waiting,
        // catching what a crash left behind, and log a stale outbox. Claimed
        // per interval: two replicas sweeping would only race to queue the
        // same relays.
        FleetJobSeam {
            name: app_events_relay::SWEEP_JOB,
            start: |deps| app_events_relay::spawn_sweep(deps.db.clone(), deps.shutdown.clone()),
        },
        // Sync a dead task into its delivery, expire what is unfinished at 30
        // days, and prune events and schema revisions past retention. Claimed
        // per interval: two replicas would only race over the same batches.
        FleetJobSeam {
            name: app_events_retention::SWEEP_JOB,
            start: |deps| {
                app_events_retention::spawn_retention(deps.db.clone(), deps.shutdown.clone())
            },
        },
        // Queue a pass for every environment with a watched table (the writers
        // a host nudge never sees: pipelines, rollups), and copy new events
        // into the Airhouse event log. Claimed per interval.
        FleetJobSeam {
            name: app_table_watch::SWEEP_JOB,
            start: |deps| app_table_watch::spawn_sweep(deps.db.clone(), deps.shutdown.clone()),
        },
        // Queue a change stream relay for every production mark that is due
        // (the nudge's backstop, every 5 s), and log a stale one. Platform
        // database only: it never opens an org's store. Claimed per interval.
        FleetJobSeam {
            name: oltp_changes_sweep::SWEEP_JOB,
            start: |deps| oltp_changes_sweep::spawn_sweep(deps.db.clone(), deps.shutdown.clone()),
        },
        // Nudge every mark once a week, so each store is drained whatever its
        // marks said. Claimed per interval.
        FleetJobSeam {
            name: oltp_changes_sweep::WEEKLY_JOB,
            start: |deps| oltp_changes_sweep::spawn_weekly(deps.db.clone(), deps.shutdown.clone()),
        },
        // Keep every default catalog app installed in every org with a
        // workspace, and bring each waiting install's store to production
        // once an operator has provisioned it. Claimed per interval.
        FleetJobSeam {
            name: catalog_installs_sweep::SWEEP_JOB,
            start: |deps| {
                catalog_installs_sweep::spawn_sweep(
                    deps.db.clone(),
                    deps.shutdown.clone(),
                    custom_apps_publisher().oltp,
                )
            },
        },
        // The read plane's lake sweep. Claimed per interval.
        crate::custom_apps_read_plane::lake_sweep_seam(),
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
        // The Layer-1 preagg cache the API router owns, the compile host an
        // invocation on a workspace with nothing promoted asks for its lazy
        // compile through, the revision resolver, the relay to the Factory and
        // the function host (over the shared data plane and the usage sink), as
        // required router state: a mount without any of them does not compile.
        // `custom_apps_functions` runs `ctx.query` through the trait without
        // importing `data_plane::query`, and a function's `ctx.semantic`
        // compiles through the same rollup-aware path as
        // `/api/projects/{id}/semantic-query`.
        .with_state(custom_apps_serve::ServeState::new(
            custom_apps_serve::ServeParts {
                preagg: preagg_ctx,
                compile: crate::runtime_host::compile_host(),
                revisions: oxy_compile_runtime::compiled_revisions(),
                relay: custom_apps_function_relay(),
                invoker: custom_apps_function_invoker(query_executor(drivers)),
                usage_counter: custom_apps_usage_counter(),
            },
        ))
}

#[cfg(test)]
#[path = "custom_apps_seams_tests.rs"]
mod tests;
