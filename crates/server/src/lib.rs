//! `oxy-server`'s library: everything the `oxy` binary runs, behind a thin
//! `main.rs` that keeps only the process entry (argv, the runtime, telemetry
//! bring-up and teardown). A library target, not more code in the binary, so
//! a test outside this crate can build what the binary builds: an integration
//! test cannot import a bin (decompose LT, 2026-11-23).
//!
//! Its crate ident is `oxy_server`, so the modules here log as
//! `oxy_server::…`. In the binary they logged as `oxy::…`, the same ident as
//! the core library's (`telemetry::sentry_filter_lt_pins_tests` pins the two
//! alike).

// Laying out the futures reached from `cli::run` exceeds rustc's
// default query depth since SeaORM 2.0 deepened its query types
// (`recursion_limit_guard`).
#![recursion_limit = "256"]

mod admission;
// The admin console shell (`/admin`, every surface's `AdminSection` merged),
// the router's dependencies (`router`, `role_manifest`, `role_middleware`) and
// `serve`'s boot refusal (`auth_provider_check`): up from `oxy-app` in
// decompose LIFT (2026-11-23). Public, as they were there: tests outside this
// crate build the real router (`token_auth`, the surfaces' route roles, the
// custom-app and experiment suites).
pub mod access_changed_listener;
pub mod admin;
pub mod agentic_surface;
mod airway_isolation;
mod app_platform;
pub mod app_state;
pub mod auth_provider_check;
mod boot_config;
pub mod driver_seams;
// Which build this process is (the image tag, and what `build.rs` stamps): up
// from `oxy-app`'s `server::build_identity` in decompose BID (2026-11-25).
// Outside `core_routes/` on purpose: `oxy-route-catalog`'s build script watches
// that directory, and the health probes are not its only reader.
pub mod build_identity;
#[cfg(test)]
mod catalog_tests;
// The one-shot commands (`compile`, `migrate`, `migrate-agents`, the stubs) and
// the process's `prepare`, which `main.rs` hands the shim: up from `oxy-app`'s
// `cli` in decompose CLI (2026-11-25).
pub mod cli;
mod commands;
pub mod compile_dispatcher;
mod core_routes;
mod custom_apps_console_ports;
mod custom_apps_contract_ports;
mod custom_apps_domain_routes;
mod custom_apps_environment_seams;
/// The function limits' boot step and the decision host (custom-apps functions split F3b).
mod custom_apps_function_runtime;
mod custom_apps_pipeline_controls;
mod custom_apps_pipeline_status;
mod custom_apps_pipeline_tables;
mod custom_apps_publisher_adapters;
mod custom_apps_read_plane;
mod custom_apps_seams;
mod custom_apps_usage_counter;
/// The mail-in queue reader: SQS and S3 behind the reader's `MailSource` port, and its fleet job.
mod mail_in_reader;
pub use custom_apps_console_ports::{
    custom_apps_console_routes, custom_apps_publish_public_route_roles,
    custom_apps_publish_public_routes, custom_apps_publish_routes, custom_apps_seed_moves,
};
/// The launcher (`oxy-api-custom-apps-launcher`, custom-apps split C11a), for
/// the remnant's integration tests, which reach it here rather than naming a
/// sibling surface. A T4 re-export, which the re-export rule allows.
pub mod custom_apps_launcher_door {
    pub use oxy_api_custom_apps_launcher::{
        LauncherState, appearance, custom_apps_activity, custom_apps_debug,
        custom_apps_shell_context, gates, home_widgets, me_apps, public_route_roles, public_routes,
        route_roles, routes, workspace_custom_apps, workspace_route_roles, workspace_routes,
    };
}
/// App events and the OLTP change stream (`oxy-api-custom-apps-data`,
/// custom-apps split C5), as the integration tests of the custom-apps surfaces
/// reach them: a sibling's tests take `oxy-server` as a dev-dependency, never
/// the data piece itself, the door the publish piece's
/// ([`custom_apps_publish_door`]) set. A T4 re-export, which the re-export rule
/// allows.
pub mod custom_apps_data_door {
    pub use oxy_api_custom_apps_data::{app_events, oltp_changes, public_routes};
}
/// The publish saga's entry points, as the integration tests and the shared
/// harness fixtures of the custom-apps surfaces reach them (custom-apps split
/// C10b-prep; `oxy-api-custom-apps-publish`'s since C10b). The door the
/// build-checks cut set: a sibling's tests take `oxy-server` as a
/// dev-dependency, never the publish piece itself. A T4 re-export, which the
/// re-export rule allows.
pub mod custom_apps_publish_door {
    pub use oxy_api_custom_apps_publish::{
        custom_apps_agent_draft, custom_apps_console_moves, custom_apps_promote,
        custom_apps_publish, custom_apps_publish_oidc,
    };
}
/// The environments piece's modules (`oxy-api-custom-apps-environments`,
/// custom-apps split C6), as `oxy-api-custom-apps`' integration tests and the
/// shared harness fixtures reach them: a sibling surface's tests take
/// `oxy-server` as a dev-dependency, never the environments piece itself. A
/// T3 re-export, which the re-export rule allows.
pub mod custom_apps_environments_door {
    pub use oxy_api_custom_apps_environments::{
        EnvironmentsState, custom_apps_env_branch, custom_apps_env_schedules,
        custom_apps_migrations, custom_apps_nonproduction, custom_apps_sandboxes,
        custom_apps_secrets, custom_apps_staging_held,
    };
}
/// The staff console's "Test notifications" (`oxy-api-notifications`'
/// `console_test`, notifications contracts PR4), as `oxy-api-custom-apps`'
/// integration tests reach its handler: a sibling surface's tests take
/// `oxy-server` as a dev-dependency, never the notifications surface itself.
/// A T3 re-export, which the re-export rule allows.
pub mod custom_apps_notifications_door {
    pub use oxy_api_notifications::console_test;
}
/// The serve surface (`/customer-apps/{*path}`: the bundle route, the function
/// request it dispatches, the live tail and the read plane's stream), as the
/// integration tests and the shared harness fixtures of the custom-apps
/// surfaces reach it (custom-apps split C7-prep), `oxy-api-custom-apps-serve`
/// since the C7 cut. The publish door's shape: a sibling's tests take
/// `oxy-server` as a dev-dependency, never the serve piece itself. A T4
/// re-export, which the re-export rule allows.
pub mod custom_apps_serve_door {
    pub use oxy_api_custom_apps_serve as serve;
}
/// The functions surface (the pipeline, the queued function job, the read
/// plane's cache and the webhooks), as
/// `oxy-api-custom-apps`' integration tests and the shared harness fixtures
/// reach it (custom-apps split C8): a sibling surface's tests take
/// `oxy-server` as a dev-dependency, never the functions piece itself. A T4
/// re-export, which the re-export rule allows.
pub mod custom_apps_functions_door {
    pub use oxy_api_custom_apps_functions::{
        app_function_executor, custom_apps_functions, public_route_roles, public_routes, webhooks,
    };
}
/// The function host (`oxy-custom-apps-host`, custom-apps functions split F5:
/// the `ctx.*` bindings, `HostPorts`, the held log, the org directory and the
/// write audit), reached the same way and for the same readers as
/// [`custom_apps_functions_door`]. A T3 re-export, which the re-export rule
/// allows.
pub mod custom_apps_host_door {
    pub use oxy_custom_apps_host::{host, org_directory, staging_held, write_record_audit};
}
/// The V8 isolates (`oxy-custom-apps-isolate`, custom-apps functions split
/// F4): the function runtime, the decision isolate and admission, as
/// `oxy-api-custom-apps`' integration tests reach the decision host. The
/// functions door's shape: a sibling's tests take `oxy-server` as a
/// dev-dependency. A T3 re-export, which the re-export rule allows.
pub mod custom_apps_isolate_door {
    pub use oxy_custom_apps_isolate::decision;
}
/// The demo seed's custom-app half (`oxy-custom-apps-seed`, custom-apps split
/// C11c): the demo fixture and the seed's ports, as `oxy-api-custom-apps`'
/// integration tests reach them: a sibling's tests take `oxy-server` as a
/// dev-dependency, never the seed itself. A T3 re-export, which the re-export
/// rule allows.
pub mod custom_apps_seed_door {
    pub use oxy_custom_apps_seed::{SeedMoves, seed_fixture, seed_llm_usage};
}
/// The operate surface (`oxy-api-custom-apps-operate`, custom-apps split
/// C11b): the read-backs, Run now, the app-data browser, the OLTP change
/// stream, the pipeline control routes and the operator logs, as `oxy-api-custom-apps`' integration tests
/// reach them: a sibling's tests take `oxy-server` as a dev-dependency, never
/// the surface itself. A T3 re-export, which the re-export rule allows.
pub mod custom_apps_operate_door {
    pub use oxy_api_custom_apps_operate::{
        OperateState, environment_scope, function_failures, function_failures_summary, functions,
        held_writes, invocation_calls, invocations, issues, logs, mail, oltp_changes, pipelines,
        releases, run, run_as_schedule,
    };
}
mod threads_seams;
pub use custom_apps_environment_seams::{
    custom_apps_env_branch_homes, custom_apps_environment_routes, custom_apps_environments_state,
    custom_apps_sandbox_token_audit,
};
/// The custom-apps assembly door (custom-apps split C11 prep): the api,
/// workspace and public trees and the admin sections exactly as the seams
/// mount them, with each tree's role declarations. The harnesses that mount
/// the custom-app surface build it through these rather than by hand, so a cut
/// of the surface into another crate edits no harness.
pub use custom_apps_seams::{
    custom_apps_admin_sections, custom_apps_api_routes, custom_apps_public_route_roles,
    custom_apps_route_roles, custom_apps_workspace_route_roles, custom_apps_workspace_routes,
};
pub use custom_apps_seams::{
    custom_apps_app_events_host, custom_apps_build_check_routers, custom_apps_build_check_routes,
    custom_apps_domain_routes, custom_apps_function_hosts, custom_apps_function_invoker,
    custom_apps_function_relay, custom_apps_function_runs, custom_apps_host_ports,
    custom_apps_launcher_state, custom_apps_operate_state, custom_apps_public_routes,
    custom_apps_publisher, custom_apps_serve_public_state, custom_apps_state,
    custom_apps_usage_counter, custom_apps_usage_sink,
};
/// The cameras sink's adapter onto the world-model live feed.
mod camera_live_feed;
/// Names the process's Postgres sessions; `main` calls it before the CLI
/// dispatches.
pub mod db_session;
// `pub` for the demo seed (`dev::seed`, decompose SD): the surfaces'
// integration tests build their fixtures on it.
#[cfg(feature = "dev-tools")]
pub mod dev;
mod drivers;
pub mod experiment_seams;
/// `oxy-api-custom-apps`' `FunctionInvoker` port over the function host
/// (custom-apps split B5).
pub mod function_invoker;
/// `oxy-api-custom-apps`' `FunctionRelay` port over `ide_proxy` (domain S2-j).
pub mod function_relay;
#[cfg(test)]
mod healthcheck_tests;
/// The workspace runtime's `IdeForwarder` port (depth E10).
pub mod ide_forwarder;
/// The relay to the Factory (`OXY_IDE_UPSTREAM`), out of `oxy-surface-core`'s
/// `pods` (domain S2-j).
pub mod ide_proxy;
mod isolation_agent;
mod isolation_port;
mod isolation_probe;
#[cfg(test)]
mod isolation_probe_tests;
mod isolation_reports;
pub mod isolation_run_tokens;
pub(crate) mod listener;
pub mod llm_call_gate;
mod logging;
/// The notifications driver ports over their one implementation
/// (notifications contracts PR3).
pub mod notifications_ports;
/// The Slack driver ports over their one implementation (Slack contracts PR1).
pub mod slack_ports;
// Core's managed-connection port, installed by `cli::prepare` (decompose CLI).
/// The decision surface's experiments port and its retention fleet job (DE-12).
pub mod decision_experiments;
/// The workspace ports the composition root wires: the opener and the local
/// DuckDB pool (depth G5b).
pub mod decision_ports;
mod metrics_server;
mod observability_boot;
mod outer_service;
/// The workspace runtime's `PlatformPublisher` port (depth E6).
pub mod platform_publisher;
mod queue_wait_metrics;
#[cfg(test)]
mod recursion_limit_guard;
pub mod role_manifest;
pub mod role_middleware;
pub mod router;
pub mod runtime_host;
#[cfg(test)]
mod served_router_tests;
#[cfg(test)]
mod shared_state_boot_tests;
mod shared_state_check;
pub mod state_seams;
mod static_assets;
pub mod surface_contexts;
mod worker_metrics;
mod worker_runtime;
/// Workspace health's reads other contexts take through their own ports
/// (the partner console's `HealthRollup`).
pub mod workspace_health_ports;
pub mod workspace_metric_executors;
pub mod workspace_ports;
/// The workspace runtime's request state, built from `AppState` (depth E11).
pub mod workspace_request_state;
pub mod workspace_sql;

use router::{SurfaceSeam, SurfaceSeams};

/// What `main.rs` calls besides the composition below: the subscriber it
/// installs before anything logs, and the span store's drain at exit.
pub use logging::init as init_logging;
pub use observability_boot::shutdown as shutdown_observability;

/// The commit this binary was built from, short form — `"dev"` for a local
/// build, since `build.rs` has only what CI puts in `GITHUB_SHA`.
///
/// Lives here rather than in a build script on `oxy` so that the platform
/// library stays build-script-free: a `rustc-env` on `oxy` would put a
/// per-commit input at the root of the graph and rebuild `oxy` plus its nine
/// direct dependents on every CI commit, where this crate is the composition
/// root and already pays that cost (internal-docs/rust-build-performance.md).
/// Up from `oxy-app` with `build.rs` in decompose BID (2026-11-25).
pub const BUILD_SHA: &str = env!("GIT_HASH");

/// The full commit CI built from (`GITHUB_SHA` at compile time), `""` for a
/// local build.
///
/// The one place a library's per-commit value is stamped. `oxy-telemetry`
/// (`service.version`) and `oxy-custom-apps` (the lifecycle-verify build key)
/// used to read `option_env!("GITHUB_SHA")` themselves, which made their
/// output differ on every CI commit and every crate above them miss the
/// compile cache. They take it from here at startup instead; this crate is
/// the composition root and recompiles per commit regardless.
pub const BUILD_COMMIT: &str = match option_env!("GITHUB_SHA") {
    Some(sha) => sha,
    None => "",
};

type SeamRouter = axum::Router;

/// The sibling crates merged at the protected-tree root. A function rather
/// than inline in `main` so the test below builds the SAME composition boot
/// does: axum rejects a colliding path eagerly on `.merge`, and each crate's
/// own probe only merges against a stand-in, never against its siblings.
///
/// `platform` is the platform database port the surfaces' guards are mounted
/// with (`from_fn_with_state`): the same one `AppState::platform_db` carries.
/// A surface whose router is concrete over its own state (domain S1) takes it
/// as that state too, and its applied `Router<()>` is lifted into this tree
/// with `.with_state(())`.
fn api_seam_routes(platform: &oxy_access::PlatformDatabase) -> SeamRouter {
    concrete_api_surfaces(platform)
        .with_state(())
        // Decision builds (`oxyc decision publish` / `promote`): behind the auth stack,
        // not the custom-app data plane the rest of the decision routes sit on.
        .merge(oxy_api_decision::routes(
            &crate::runtime_host::decision_ports(),
        ))
    // Tenancy's onboarding and the notifications inbox are built over the
    // state: `state_seams`.
    // `oxy-api-documents` needs the driver ports: `driver_seams`.
    // The custom-app console, lists and home are built over the state
    // too: `state_seams`.
}

/// The api seam's surfaces whose routers are concrete over their own state
/// (domain S1): each applies `platform` (or no state) inside the surface, and
/// [`api_seam_routes`] lifts the merged `Router<()>` into its tree once.
fn concrete_api_surfaces(platform: &oxy_access::PlatformDatabase) -> axum::Router {
    oxy_api_github::routes(platform.clone())
        .merge(oxy_api_tenancy::routes(
            platform.clone(),
            custom_apps_contract_ports::app_cache_invalidation(),
        ))
        // The partner console publishes a client's app through the custom-app
        // surface's `AppLifecycle`, which this root hands it (a surface may not
        // depend on another).
        .merge(
            oxy_api_tenancy::partner_console::routes(
                workspace_health_ports::health_rollup(),
                custom_apps_contract_ports::app_cache_invalidation(),
            )
            .layer(axum::Extension(custom_apps_console_ports::app_lifecycle())),
        )
        .merge(oxy_api_frontline::routes(
            platform.clone(),
            custom_apps_contract_ports::app_cache_invalidation(),
        ))
        .merge(oxy_api_identity::routes(
            platform.clone(),
            custom_apps_contract_ports::live_builds(),
        ))
        .merge(oxy_api_operating_graph::routes(platform.clone()))
        .merge(oxy_api_slack::routes(platform.clone()))
        .merge(oxy_api_threads::routes())
        .merge(oxy_api_workspaces::routes(platform.clone()))
        // Assume-role (`/assume*`), `oxy-api-admin`'s since the admin split
        // (2026-11-20): at this root, NOT behind the staff door, because acting
        // closes `/admin` and the exit cannot live behind the door it locks.
        // Undeclared (FleetOk), as `oxy-app`'s global tree merged it. With it
        // since 2026-11-21, the org member's flag read
        // (`/orgs/{org_id}/feature-flags`): `org_middleware` re-applied, as
        // `build_org_routes` mounted it, declared FleetOk.
        .merge(oxy_api_admin::routes(platform))
}

/// The sibling crates merged beside the public tree, outside the auth stack.
fn public_seam_routes() -> SeamRouter {
    core_routes::public_routes()
        .merge(oxy_api_frontline::public_routes().with_state(()))
        // Signing in is built over the state: `state_seams`.
        // The custom-app public tree (health, logs, webhooks, the shell and
        // events) is built over the state: `state_seams`. Its data plane and
        // one-shot ask (`oxy-api-custom-apps-agent`, domain CA3) and Slack's
        // webhooks need the driver ports: `driver_seams`.
        // Decision runs, on the custom-app data plane's gate.
        .merge(oxy_api_decision::public_routes(
            &crate::runtime_host::decision_ports(),
        ))
        // The GitHub App's webhook takes the `CompileHost` from the state:
        // `state_seams`.
        // The OAuth callbacks (`/quickbooks/oauth/callback`,
        // `/oauth/{provider}/callback`), `oxy-api-workspace-config`'s since
        // 2026-11-21: the vendor redirects a bare browser here, and the
        // single-use state nonce is the guard.
        .merge(oxy_api_workspace_config::public_routes().with_state(()))
}

/// The sibling crates merged inside the `/{workspace_id}` nest. `platform` is
/// the platform database port, as [`api_seam_routes`] takes it: the state of
/// the surfaces concrete over it (domain S1).
fn workspace_seam_routes(platform: &oxy_access::PlatformDatabase) -> SeamRouter {
    // Tenancy's onboarding, the workspace's configured resources
    // (`oxy-api-workspace-config`) and its meta, members and lockdown
    // (`oxy-api-workspaces`) are built over the state: `state_seams`.
    oxy_api_tenancy::workspace_routes()
        .with_state(())
        // Airway's leases and the schedules' fires need the driver ports:
        // `driver_seams`. The workspace's custom apps and their secrets are
        // built over the state: `state_seams`.
        .merge(
            oxy_api_experiment::workspace_routes(
                platform.clone(),
                crate::runtime_host::task_queue(),
            )
            .with_state(()),
        )
        // Airdynamic's HTTP producer and rescore (plan S15), and a module world's builds,
        // whose publish authority and build store are the decision ports' `apps`.
        .merge(
            oxy_api_airdynamic::workspace_routes(
                platform.clone(),
                crate::runtime_host::task_queue(),
                crate::runtime_host::decision_ports().apps,
            )
            .with_state(()),
        )
        // Metric monitoring, the staging compile (`oxy-api-previews`), the
        // eval runs and the observability console are built over the state:
        // `state_seams`.
        .merge(oxy_api_identity::workspace_routes(platform.clone()).with_state(()))
        .merge(oxy_api_threads::workspace_routes(platform.clone()).with_state(()))
    // The semantic surface is built over the state too: `state_seams`.
}

/// The sibling crates merged into the curated `/external/api/{workspace_id}`
/// tree standalone apps call. The metric-monitoring anomaly inbox and the
/// semantic surface's three are built over the state: `state_seams`.
fn external_seam_routes() -> SeamRouter {
    oxy_api_world_model::external_routes(llm_call_gate::PgLlmCallGate::process_pool())
        .with_state(())
}

/// Every surface this composition root mounts, by seam. `cli` forwards it into
/// `serve`'s `api_router`. A function rather than inline in `main` for the
/// reason `api_seam_routes` is one: `served_router_tests` builds the router from
/// the SAME value boot hands over, so "cloud mode serves `/orgs`" is checked
/// against the real composition and not a copy of it.
///
/// Roles travel WITH the routes. `oxy-api-github` mounts a Postgres-only
/// surface on the api seam, so the FleetOk default is the truth and it declares
/// nothing there. Its GitHub App webhook (`POST /webhooks/github`, out of
/// `oxy-app`'s public tree on 2026-11-15) rides `public` — GitHub carries no
/// user credential, so the handler verifies its HMAC instead — and is declared
/// `*` FleetOk, as `route_fleet` declared it (Postgres and the compile queue).
/// Tenancy's onboarding clones a repository and scaffolds `config.yml` onto
/// node-local disk, and its partner console's create-org scaffolds the new
/// org's Default workspace — neither can take that default, and no type gate
/// inside the binary can see across the crate line to stop them.
/// `oxy-api-documents` is Postgres + presigned S3 everywhere but
/// `POST /documents/ask`, which resolves an agent config out of the working
/// copy, so it declares that one route.
///
/// `oxy-api-frontline` is Postgres-only too, but it declares its FleetOk
/// explicitly: its routes left `route_fleet`, whose type gate stated that, and
/// it is the one surface on the PUBLIC seam — PIN sign-in and the kiosk binding
/// sit outside the auth stack by design.
///
/// Each seam is named for which side of the auth stack it lands on (see
/// `SurfaceSeams`), so a route cannot change sides by argument order: `public`
/// is the only one outside auth.
///
/// `oxy-api-custom-apps` is the second surface on the public seam: its health,
/// logs and client-error reads authenticate inline, before they look the app up,
/// and read the build store and ClickHouse, which every replica has. Its
/// `/customer-apps/{*path}` route rides `outer`, with its declarations in
/// `outer_decls` (absolute, because that router sits beside `/api`). On
/// `admin` (the admin split, PR 2): the staff console's CI publish tokens,
/// `/app-publish-tokens*`, behind `PlatformApps`, declaring nothing (the
/// console's `/{*rest}` FleetOk wildcard places them, as before).
///
/// `oxy-api-notifications` rides the api seam at the `/api` root, where
/// `build_global_routes` had its routes, and declares every one FleetOk
/// (Postgres and the org's store only). Its two queue kinds join `tasks`, and its
/// boot hooks — the inline transport, the run observers, push, the settings
/// reconcile — ride `notifications`, without which `serve` and `worker` refuse
/// to start.
///
/// `oxy-api-airway` rides the workspace seam and declares its five routes
/// FleetOk: the report upload (an S3 write that must not need the ide), the
/// two `/airway-pipelines` reads (the compile boundary and a static list), and
/// the two single-flight lease routes (one SELECT, one DELETE in Postgres).
///
/// `oxy-api-slack` fills two seams, as frontline does: Slack's webhooks, the
/// OAuth callback and the account-link page ride `public` (no user credential:
/// each webhook is signature-verified in its handler), and the org's install
/// and installation routes ride `api` with the org middlewares re-applied. All
/// seven are FleetOk (Postgres and Slack's API).
///
/// `oxy-api-world-model` fills two seams: the live feed, foot traffic,
/// competitors, and (since 2026-11-15, out of `oxy-app`'s `api/video.rs`) the
/// UniFi camera list and the weather tiles and readings ride `workspace` (all
/// FleetOk: Postgres and the vendors' APIs), and the same seven plus the LLM
/// proxy ride `external`, the curated `/external/api` tree standalone apps call
/// with an API key. Its tailer, reaper and camera bridge join `background`.
/// Its customer-app twins and (since 2026-11-15, out of `oxy-app`'s public
/// tree) the Toast order webhook ride `public`, the webhook declared `*`
/// FleetOk as `route_fleet` declared it (the compile boundary and Postgres).
///
/// `oxy-api-metric-monitoring` (2026-11-15) fills two seams too: the metric
/// tree, `/semantic/monitors` and the anomaly inbox ride `workspace` (all
/// seventeen FleetOk: the compile boundary, Postgres and the warehouses), and
/// the inbox again rides `external`, where the SDK's `client.anomalies.*` calls
/// it. Its anomaly handlers extract the `AgenticState` extension this crate
/// layers over both seams.
///
/// `oxy-api-observability` (2026-11-15) fills `workspace` only: the
/// tenant-facing observability console's `/traces`, `/metrics` and
/// `/execution-analytics` nests (six declarations, all FleetOk: the
/// ClickHouse product store every replica reaches alike).
///
/// `oxy-api-automations` (2026-11-15) fills `workspace` only: the
/// compile-boundary automation listing (`/procedures`, `/automations`) and
/// `/agentic-schedules` (eight declarations, all FleetOk: the compile boundary
/// and Postgres). Its schedule handlers extract the `AgenticState` extension
/// this crate layers over the workspace seam, and run-now takes the
/// `PlatformContext` the workspace middleware inserts.
///
/// `oxy-api-workspace-config` (2026-11-15) fills `workspace` only: the
/// workspace's own configured resources, `/databases` (the list, a database's
/// schema, the onboarding inspection) and `/secrets` (nine declarations, all
/// FleetOk: the in-memory config, the warehouses and Postgres). Each write
/// takes `WorkspaceAdmin` in its handler, as before.
///
/// `oxy-api-identity` fills six seams, each where its routes sat in
/// `oxy-app`'s router: the caller's tokens, the session's halves of `oxyc
/// login`, `/logout`, the mobile sign-in approval and an org's API access ride
/// `api` (the org half re-applies `org_middleware` + the subscription guard);
/// signing in, `GET /user`, the CLI's halves, the ticket redeem, the OIDC
/// exchange and leak reports ride `public`; the legacy `/api-keys` and the
/// workspace's `/api-tokens` ride `workspace`; the two token sections ride
/// `admin`; the legacy key operations and `GET /user` ride `openapi`; the
/// token sweep rides `global_ticks`. Every route is FleetOk (Postgres only).
///
/// `oxy-api-operating-graph` rides `api` in two halves, each where it sat in
/// `build_global_routes`: `/work` at the root (no org gate: a frontline worker
/// holds no org membership) and the locations, positions and assignments under
/// `/orgs/{org_id}` with `org_middleware` + the subscription guard re-applied.
/// All nine paths are declared FleetOk (Postgres only).
///
/// `oxy-api-threads` (2026-11-16) fills `api`, `workspace`, `openapi`,
/// `background` and `admin`. Org chat rides `api` at the root, where
/// `build_global_routes` had it (five paths, all FleetOk, the SSE stream
/// included: a fan-out over Postgres), and its delivery listener — the
/// `LISTEN` connection that wakes this replica's streams for a message
/// another replica took — rides `background` (`chat_delivery_listener`,
/// which `serve` refuses to boot without). On `workspace`: a
/// workspace's threads, the run logs, the agent listing and builder
/// availability, and a run's artifacts, chart files and result files (ten
/// declarations, all FleetOk: Postgres and the S3-mirrored runtime
/// artifacts), with the nine thread and agent operations the curated
/// document has always listed. On `admin` (the admin split): the staff
/// console's Explorer, `/explorer/threads` and `/explorer/runs` (two
/// declarations, FleetOk: Postgres), behind `PlatformExplorer`.
///
/// `oxy-api-workspaces` (2026-11-16) fills `api`, `workspace` and
/// `openapi`. On `api`: an org's workspace list, delete and rename under
/// `/orgs/{org_id}`, with `org_middleware` + the subscription guard
/// re-applied as `build_org_routes` wrapped them (three paths, FleetOk, cloud
/// only like the global tree). On `workspace`: a workspace's `/meta`, its
/// members and role overrides, the Oxy-staff lockdown and the app
/// integrations (five declarations, FleetOk), with the two operations the
/// curated document has always listed (`GET /workspaces/{workspace_id}`, `GET
/// /orgs/{org_id}/workspaces`).
///
/// `oxy-api-semantic` (2026-11-16) fills `workspace`, `external` and
/// `openapi`. On `workspace`: the Dev Portal's SQL execute (`/sql/{pathb64}`,
/// `/sql/query`), the semantic explorer (`/semantic`, `/semantic/compile`, a
/// topic's and a view's details), `/semantic/objects`, `/context-graph/sources`,
/// the compile boundary's revision reads (`/revision`, `/revision/files`,
/// `/revision/files/content`) and the pre-aggregation status and rebuild
/// (thirteen declarations, `*` FleetOk as `route_fleet` wrote them: the compile
/// boundary first, the warehouses, Postgres and the blob bucket). On
/// `external`: `/sql/query`, `/semantic` and `/semantic/compile`, the three
/// the curated API-key tree has always served. On `openapi`: `POST
/// /{workspace_id}/sql/query`, the data-plane operation `oxyc schema` answers.
///
/// `oxy-api-previews` (2026-11-14) fills its own seam, `previews`: the
/// `/{workspace_id}/previews` routes, beside the workspace tree behind the
/// access check alone, all FleetOk. Its four task kinds join `tasks` and the
/// TTL sweep joins `background`; `serve` refuses to start without them. (The
/// held runs' per-pass sweep is rows only and stays below, in `previews::queue`.)
///
/// `oxy-api-experiment` rides the workspace seam too (experiments and declared
/// worlds under `/{workspace_id}`), declaring write-back apply IdeOnly (it creates
/// a git worktree in the working copy). Its five task kinds join the custom-app
/// ones in `tasks`, and its tick — the one piece of singleton work the global
/// driver runs for it each pass — is the first `global_ticks` entry.
///
/// `oxy-api-decision` rides the public seam (its routes authenticate the caller
/// inline and answer "not found" for an app the caller cannot open), adds the
/// `decision_run` task kind, and hands `ctx.math` its door through
/// `decision_runs`.
pub fn surface_seams() -> SurfaceSeams {
    SurfaceSeams {
        api: SurfaceSeam {
            routes: api_seam_routes(&workspace_ports::platform_db()),
            decls: oxy_api_tenancy::onboarding::route_roles()
                .iter()
                .chain(oxy_api_tenancy::route_roles())
                .chain(oxy_api_tenancy::partner_console::route_roles())
                .chain(oxy_api_documents::route_roles())
                .chain(oxy_api_frontline::route_roles())
                .chain(oxy_api_identity::route_roles())
                .chain(oxy_api_operating_graph::route_roles())
                .chain(oxy_api_notifications::route_roles())
                .chain(custom_apps_seams::custom_apps_route_roles())
                .chain(oxy_api_slack::route_roles())
                .chain(oxy_api_threads::route_roles())
                .chain(oxy_api_workspaces::route_roles())
                .chain(oxy_api_decision::route_roles())
                .chain(oxy_api_admin::route_roles())
                .copied()
                .collect(),
        },
        workspace: SurfaceSeam {
            routes: workspace_seam_routes(&workspace_ports::platform_db()),
            decls: oxy_api_tenancy::onboarding::workspace_route_roles()
                .iter()
                .chain(oxy_api_tenancy::workspace_route_roles())
                .chain(oxy_api_airway::route_roles())
                .chain(custom_apps_seams::custom_apps_workspace_route_roles())
                .chain(oxy_api_experiment::workspace_route_roles())
                .chain(oxy_api_airdynamic::workspace_route_roles())
                .chain(oxy_api_world_model::workspace_route_roles())
                .chain(oxy_api_metric_monitoring::workspace_route_roles())
                .chain(oxy_api_observability::workspace_route_roles())
                .chain(oxy_api_automations::workspace_route_roles())
                .chain(oxy_api_workspace_config::workspace_route_roles())
                .chain(oxy_api_previews::workspace_route_roles())
                .chain(oxy_api_identity::workspace_route_roles())
                .chain(oxy_api_threads::workspace_route_roles())
                .chain(oxy_api_workspaces::workspace_route_roles())
                .chain(oxy_api_semantic::workspace_route_roles())
                .chain(oxy_api_eval::workspace_route_roles())
                .copied()
                .collect(),
        },
        // Workspace previews, beside the workspace tree behind the access
        // check alone. The routes are built over the state (`state_seams`);
        // their declarations ride here.
        previews: SurfaceSeam {
            routes: axum::Router::new(),
            decls: oxy_api_previews::route_roles().to_vec(),
        },
        public: SurfaceSeam {
            routes: public_seam_routes(),
            decls: core_routes::public_route_roles()
                .iter()
                .chain(oxy_api_frontline::public_route_roles())
                .chain(oxy_api_identity::public_route_roles())
                .chain(custom_apps_seams::custom_apps_public_route_roles())
                .chain(oxy_api_custom_apps_agent::route_roles())
                .chain(oxy_api_decision::public_route_roles())
                .chain(oxy_api_slack::public_route_roles())
                .chain(oxy_api_world_model::public_route_roles())
                .chain(oxy_api_github::public_route_roles())
                .chain(oxy_api_workspace_config::public_route_roles())
                .copied()
                .collect(),
        },
        // Routes only: the curated external tree carries no declarations.
        external: external_seam_routes(),
        // `/api/_catalog`, with the route table it serves bound in: the table
        // is generated by `oxy-route-catalog`'s build script, and the
        // handler is this binary's (`core_routes`). Passed, not global: a
        // composition that dropped it would serve no catalog at all.
        catalog: SurfaceSeam {
            routes: core_routes::catalog_routes(oxy_route_catalog::catalog()),
            decls: core_routes::catalog_route_roles().to_vec(),
        },
        // Staff-console sections, each behind the capability it names.
        // `oxy-api-billing`'s: the weekly custom-app usage report
        // (`/admin/usage-report*`, `PlatformOperate`) and who gets it
        // (`/admin/usage-report/recipients*`, `PlatformGrants`) since admin
        // split PR 8b. They share no path with another section, so their
        // place in the list does not matter.
        admin: oxy_api_billing::admin_sections()
            .into_iter()
            .chain(oxy_api_tenancy::admin_sections(
                custom_apps_contract_ports::app_cache_invalidation(),
            ))
            // The per-org OLTP console (`PlatformOltp`) and the Airhouse fleet
            // (`PlatformAirhouse`): tenancy's third and fourth sections until
            // crate-depth B2 moved them beside their handlers. Right after
            // tenancy's, so the merge order is the one it had.
            .chain(oxy_api_data_plane::admin_sections())
            .chain(oxy_api_workspace_health::admin_sections(
                crate::runtime_host::task_queue(),
            ))
            .chain(oxy_api_airway::admin_sections())
            // The secret copy between workspaces (`/admin/secrets/copy`,
            // `PlatformOrgs`): `oxy-api-workspace-config`'s, beside the secrets it copies.
            .chain(oxy_api_workspace_config::admin_sections())
            .chain(oxy_api_identity::admin_sections(
                custom_apps_contract_ports::app_cache_invalidation(),
            ))
            // Admin → Observability is built over the state: `state_seams`.
            .chain(oxy_api_threads::admin_sections())
            // The custom-app CI publish tokens are built over the state:
            // `state_seams`.
            // The platform audit log (`/admin/audit*`, `PlatformAudit`) and
            // the grant table (`/admin/app-admins*`, `PlatformGrants`),
            // `oxy-api-admin`'s since 2026-11-20, and the feature-flag console
            // (`/admin/feature-flags*`, `PlatformOperate`) since 2026-11-21.
            .chain(oxy_api_admin::admin_sections())
            .collect(),
        // Staff-console trees nested beside `/admin`, each behind the staff
        // door, the refusal while acting and the capability it names, in
        // the order `oxy-app` nested them: the task fleet's console
        // (`/admin/internal-jobs`, `oxy-api-admin`'s), then the compile
        // console (`/admin/compiles`, `oxy-api-previews`'), which is built
        // over the state and appended after these (`state_seams`).
        admin_nests: oxy_api_admin::admin_nests(
            crate::runtime_host::run_observers(),
            crate::runtime_host::run_queue(),
            oxy_feature_flags::port(),
            std::sync::Arc::new(oxy_commands::drivers::lanes::lane_map().clone()),
        ),
        // Operations the surfaces document, merged into the served OpenAPI
        // document (`oxyc schema` reads it).
        openapi: vec![
            core_routes::openapi(),
            oxy_api_tenancy::openapi(),
            oxy_api_identity::openapi(),
            oxy_api_custom_apps_agent::openapi(),
            oxy_api_threads::openapi(),
            oxy_api_workspaces::openapi(),
            oxy_api_semantic::openapi(),
        ],
        // The custom-app task kinds a worker runs, the background jobs a serve
        // process starts, and the outer `/customer-apps/{*path}` mount. The task
        // executors and the sandbox maintenance job are `oxy-api-custom-apps`'
        // (they were `oxy-app`'s until its second lift); the sweeps and usage
        // jobs are in `oxy-custom-apps`, and the mount is `oxy-api-custom-apps`'s.
        // The drivers name none of it, and refuse to start if any of it is
        // missing here.
        tasks: custom_apps_seams::tasks()
            .into_iter()
            .chain(surface_tasks())
            .collect(),
        // Chat's delivery listener first: `new_agentic_state` started it
        // ahead of every other listener, before it moved (2026-11-16).
        background: threads_seams::background()
            .into_iter()
            .chain(custom_apps_seams::background())
            .chain(access_changed_listener::background())
            // The camera bridge registers its sink before the feed's tailer
            // starts (it was one seam with it until the domain backlog cut).
            .chain(camera_live_feed::background())
            .chain(oxy_api_world_model::background())
            .chain(oxy_api_previews::background())
            .collect(),
        // The jobs whose answer is global rather than per replica: started by
        // every process that runs singleton work (each `oxy worker`, an
        // `all`/`ide` serve), each claiming its interval in `fleet_job_claims`.
        fleet_jobs: fleet_jobs(),
        global_ticks: global_ticks(),
        outer_decls: oxy_api_custom_apps_serve::serve_dispatch_roles().to_vec(),
        // Opens a decision run's module on its own V8 isolate.
        // What `ctx.math` starts and reads decision runs through.
        decision_runs: Some(oxy_api_decision::decision_runs(
            crate::runtime_host::decision_ports(),
        )),
        post_migrate: Some(custom_apps_seams::post_migrate()),
        example_apps: Some(oxy_custom_apps_seed::example_apps::<
            custom_apps_seams::SeamPublisher,
        >()),
        notifications: Some(oxy_api_notifications::seam()),
    }
}

/// The jobs whose answer is global rather than per replica: started by every
/// process that runs singleton work (each `oxy worker`, an `all`/`ide` serve),
/// each claiming its interval in `fleet_job_claims`. Its own list, so
/// [`surface_seams`] stays a table of one line per seam.
fn fleet_jobs() -> Vec<oxy_surface_core::seams::FleetJobSeam> {
    custom_apps_seams::fleet_jobs()
        .into_iter()
        // Decision retention (DE-12): old runs' totals and Airhouse detail.
        .chain(decision_experiments::fleet_jobs())
        // The inbox's window: notifications, their sends and their text in
        // the org's store, past `OXY_NOTIFICATION_RETENTION_DAYS`.
        .chain(oxy_api_notifications::fleet_jobs())
        // The Insights Inbox's window: closed anomaly events past
        // `OXY_ANOMALY_RETENTION_DAYS`, whole, with their ledger rows.
        .chain(oxy_api_metric_monitoring::fleet_jobs())
        .collect()
}

/// The task kinds a worker runs after custom apps', in order. Its own list, so
/// [`surface_seams`] stays a table of one line per seam.
fn surface_tasks() -> Vec<oxy_surface_core::seams::TaskSeam> {
    experiment_seams::tasks()
        .into_iter()
        .chain(oxy_api_notifications::tasks())
        // Insights delivery, queued by a monitor scan's `notify:` block
        // (in-tree in `oxy-app` until 2026-11-21).
        .chain(oxy_api_metric_monitoring::tasks())
        .chain(oxy_api_previews::tasks())
        .chain(oxy_api_decision::tasks())
        // An Airdynamic world's score run.
        .chain(oxy_api_airdynamic::tasks())
        .collect()
}

/// The ticks the global singleton driver runs each pass, in order. Its own list, so
/// [`surface_seams`] stays a table of one line per seam.
fn global_ticks() -> Vec<oxy_surface_core::seams::GlobalTickSeam> {
    oxy_api_experiment::global_ticks()
        .into_iter()
        .chain(oxy_api_identity::global_ticks())
        // Closes decision runs whose worker lost them, read or not (DE-11).
        .chain(oxy_api_decision::global_ticks())
        // Airdynamic score schedules: reconciled from compiled worlds, fired once per slot.
        .chain(oxy_api_airdynamic::global_ticks())
        // The weekly custom-app usage report, once per loop of the
        // driver (`TickPass::EveryLoop`), where `oxy-app` called it inline.
        .chain(custom_apps_seams::usage_report_ticks())
        .collect()
}

/// Who owns which `oxy` subcommand. The parser is `oxy-cli-shim`'s and knows
/// no command. This binary owns the long-lived ones (`start`, `serve`,
/// `worker`), listed first; [`cli`] owns the one-shot rest. The hidden
/// `oxy dev` group (`seed`, dev `compile`, and `test` from `oxy-api-eval`)
/// exists only with the `dev-tools` feature, which the release build leaves
/// off (`dev.rs`); the one-release top-level `oxy seed` / `oxy test` aliases
/// were deleted 2026-11-26. `oxy airway` was
/// `oxy-api-airway`'s until it moved to `oxyc airway` on 2026-11-21.
pub fn cli_owners() -> Vec<oxy_cli_shim::Owner<SurfaceSeams>> {
    let mut owners = vec![oxy_cli_shim::Owner::of::<commands::ServerCommand>(
        |command, seams| Box::pin(commands::run(command, seams)),
    )];
    #[cfg(feature = "dev-tools")]
    owners.push(oxy_cli_shim::Owner::of::<dev::DevGroup>(
        |command, seams| Box::pin(dev::run(command, seams)),
    ));
    owners.push(oxy_cli_shim::Owner::of::<cli::SubCommand>(
        |command, seams| Box::pin(cli::run(command, seams)),
    ));
    owners
}

/// The auth port every `oxy-authn` entry point in this crate is handed: this
/// process's platform database and master key (`oxy_platform::ProcessPlatformDb`).
pub(crate) fn auth_platform() -> oxy_authn::ports::AuthPlatform {
    oxy_authn::ports::AuthPlatform::new(oxy_platform::ProcessPlatformDb)
}

#[cfg(test)]
mod tests;
