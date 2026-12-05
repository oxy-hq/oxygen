//! `oxy serve`'s body (`oxy start` runs it too, after its containers): the
//! boot checks, the migrations, the process-wide installs, and then the
//! listeners ([`listen`]). Out of `oxy-server` with domain G-root-a part 2
//! (audit B7), so an ordinary edit there no longer recompiles it.
//!
//! What it needs from the composition root comes in through [`ServeHost`],
//! which `oxy-server` implements (`commands::serve::ServeComposition`): the
//! shared boot steps ([`BootHost`]), the router assembly (the main and the
//! internal application, built over `SurfaceSeams` after migrations), and the
//! few tier-3 reads the listener's banner and limits take. `oxy-server` keeps
//! `main`, the CLI parsing (`ServeArgs`) and the dispatch.

mod listen;

use async_trait::async_trait;
use axum::Router;
use oxy_config::local_workspace::resolve_local_workspace_path;
use oxy_platform::db::establish_connection;
use oxy_shared::errors::OxyError;
use oxy_shared::fleet_role::current_process_role;
use oxy_shared::serve_mode::{LOCAL_WORKSPACE_ID, ServeMode};
use oxy_shared::state_dir::get_state_dir;
use tokio_util::sync::CancellationToken;

use crate::boot::{BootHost, init_feature_flags};

/// `oxy serve`'s arguments, as the body reads them. Built by `oxy-server` from
/// its `ServeArgs` (the clap struct, whose doc comments are the `--help`
/// text). `--no-workers` is not here: it is resolved against the process role,
/// so only after the boot declared it ([`ServeHost::workers_disabled`]).
#[derive(Debug, Clone)]
pub struct ServeOptions {
    /// `--local`: the legacy single-workspace, no-auth mode.
    pub local: bool,
    /// `--enterprise`.
    pub enterprise: bool,
    /// `--host` and `--port`: the main listener.
    pub host: String,
    pub port: u16,
    /// `--internal-host` and `--internal-port` (0 disables it): the
    /// auth-disabled internal API listener.
    pub internal_host: String,
    pub internal_port: u16,
    /// `--http2-only`: HTTPS with HTTP/2, over `--tls-cert` / `--tls-key` when
    /// both files exist, else the bundled localhost pair.
    pub http2_only: bool,
    pub tls_cert: String,
    pub tls_key: String,
}

/// What the router assembly is handed (`oxy-server`'s `create_web_application`
/// and `create_internal_application`).
pub struct ServeBuild {
    pub mode: ServeMode,
    pub enterprise: bool,
    pub observability: Option<std::sync::Arc<dyn oxy_observability::ObservabilityStore>>,
    pub startup_cwd: std::path::PathBuf,
    pub shutdown_token: CancellationToken,
    pub disable_inprocess_workers: bool,
    /// Whether to build the internal application too (`--internal-port` > 0).
    pub internal: bool,
}

/// The applications [`ServeHost::build_apps`] assembled.
pub struct ServeApps {
    /// The main application: `/api`, the custom-app outer route, the
    /// SwaggerUI tree, the static fallback and the external API.
    pub app: Router,
    /// The internal API application, when [`ServeBuild::internal`] asked for it.
    pub internal_app: Option<Router>,
}

/// Dev sign-in, when it is enabled (`oxy_api_identity::sign_in`), for the
/// startup banner.
#[derive(Debug, Clone, Copy)]
pub struct DevLogin {
    /// The variable that enabled it (`dev_login_source`, else
    /// `OXY_DEV_LOGIN_EMAILS`).
    pub source: &'static str,
    /// Whether it answers loopback callers only (`dev_login_is_loopback_only`).
    pub loopback_only: bool,
}

/// What `oxy serve`'s body needs from the composition root beyond the shared
/// boot steps. Implemented by `oxy-server`; required, never an `Option`.
#[async_trait(?Send)]
pub trait ServeHost: BootHost {
    /// Before anything is built: refuse a composition that dropped a
    /// custom-app task kind or background job (`router::require_custom_apps`).
    fn require_composition(&self) -> Result<(), OxyError>;

    /// The services `OXY_SERVICE_TOKENS` configures, and the `users` row
    /// behind each (`oxy_authn::token::service`).
    async fn init_service_tokens(&self) -> Result<(), OxyError>;

    /// Whether the parsed config names a sign-in provider
    /// (`auth_provider_check::provider_configured`).
    fn auth_provider_configured(&self) -> bool;

    /// `--no-workers`, else `OXY_DISABLE_INPROCESS_WORKERS`, else derived from
    /// the process role (`ServeArgs::workers_disabled`). After the role is
    /// declared.
    fn workers_disabled(&self) -> bool;

    /// Assemble the main application and, when asked, the internal one,
    /// consuming the surface seams the host holds. Starts the boot jobs. Hands
    /// back what the listeners need from the composition root.
    async fn build_apps(
        self: Box<Self>,
        build: ServeBuild,
    ) -> Result<(ServeApps, Box<dyn ListenHost>), OxyError>;
}

/// What `oxy serve`'s listeners ([`listen`]) need from the composition root:
/// the tier-3 reads of the banner and the runtime limits, and the `/metrics`
/// listener. Handed back by [`ServeHost::build_apps`].
#[async_trait(?Send)]
pub trait ListenHost {
    /// Resolve the runtime limits whose gauges must not read 0 until first use
    /// (the custom-app bundle cache budget), logging each.
    fn resolve_runtime_limits(&self);

    /// `/metrics` on its own port when `OXY_METRICS_PORT` says so. A bind
    /// failure is logged and stepped over.
    async fn start_metrics_server(&self, shutdown: CancellationToken);

    /// Dev sign-in, when enabled, for the banner.
    fn dev_login(&self) -> Option<DevLogin>;
}

pub async fn start_server_and_web_app(
    args: ServeOptions,
    mut host: Box<dyn ServeHost>,
) -> Result<(), OxyError> {
    // Every deployment variable the app layer reads, parsed once and validated:
    // a value the process cannot use refuses the boot here, naming the variable,
    // instead of being read as absent somewhere down the request path.
    // Then OXY_ROLE → ide | serve | worker | all (default). Read once so the
    // routing middleware can enforce the FS-routing boundary.
    let role = host.init_config_and_role()?;

    // Any role but `all` shares state with other nodes, and these settings are
    // what make the state shareable. Refuse here, before anything is built,
    // rather than boot onto this node's disk. Same reason for sign-in: a fleet
    // process with no provider would serve every request as the guest user.
    host.check_process_env(role, args.local)?;

    // Before anything is built: a composition that dropped a custom-app task
    // kind or background job would otherwise boot and fail later, as tasks
    // that never run; one whose seam hands in a kind this root registers would
    // panic a background loop. (The outer mount is built below, over the driver
    // ports, and cannot be left out.)
    host.require_composition()?;

    if std::env::var("OXY_DATABASE_URL").is_err() {
        return Err(OxyError::RuntimeError(
            "OXY_DATABASE_URL environment variable is required.\n\n\
            Options:\n\
            1. Use 'oxy start' to automatically start PostgreSQL with Docker\n\
            2. Set OXY_DATABASE_URL to your PostgreSQL connection string:\n\
               export OXY_DATABASE_URL=postgresql://user:password@localhost:5432/oxy"
                .to_string(),
        ));
    }

    // The notifications surface's hooks (`SurfaceSeams::notifications`): the
    // inline transport the write path delivers through, the run observers — a
    // run this process drives to a terminal failure is announced to whoever
    // started it (`oxy.run_failed`); an Ask run whose asker wanted to hear when
    // it ended, done or failed, to them (`oxy.ask_finished`), and each time it
    // stops to ask them something (`oxy.ask_waiting`) — and the push transports.
    // Registered here rather than lazily so an operator learns at boot whether
    // push is live — the whole point of `Push::name` is that "not configured"
    // and "configured and silent" are distinguishable, and that is worth one
    // log line at startup rather than being inferred from the absence of
    // notifications.
    if host.install_notifications()? {
        tracing::info!(
            "no push transport configured — notifications are inbox-only \
             (web: OXY_VAPID_PRIVATE_KEY, OXY_VAPID_PUBLIC_KEY, OXY_VAPID_SUBJECT; \
             iOS: OXY_APNS_KEY_P8, OXY_APNS_KEY_ID, OXY_APNS_TEAM_ID; \
             Android: OXY_FCM_SERVICE_ACCOUNT_JSON)"
        );
    }

    // In local mode, autodetect a running local Airhouse stack
    // (docker-compose.airhouse.yml) and inject the well-known AIRHOUSE_*
    // defaults so per-workspace provisioning works without manual env
    // configuration. Must run before AirhouseConfig is read below.
    if args.local {
        airhouse::config::autodetect_local_airhouse().await;
    }

    // Fail fast if Airhouse vars are partially set.
    check_airhouse_config()?;

    // Skip when a dedicated migrator already ran the schema (the Helm
    // pre-upgrade migrate Job, or the canonical StatefulSet migrator). The chart
    // sets `OXY_SKIP_MIGRATIONS=1` on the stateless serve fleet; honouring it
    // here avoids every serve pod re-running (and, pre-advisory-lock, racing)
    // the full migrator on boot. Unset → migrate as before (single-node / dev).
    // In Kubernetes: the master key, from `server_keys` (sealed by KMS), before
    // anything can seal a value. Again after migrations, for a database that had
    // no `server_keys` yet.
    host.load_master_key().await?;
    if host.skip_migrations_requested() {
        println!("serve: OXY_SKIP_MIGRATIONS set — skipping migrations (run by the migrate Job)");
    } else {
        println!("serve: running database migrations");
        host.run_migrations(args.enterprise).await?;
    }
    // Every role, `all` included: refuse a key that cannot open what this
    // database's secrets were sealed with. After migrations, because the check
    // value lives in `server_keys`.
    host.load_master_key().await?;
    host.check_encryption_key().await?;
    // Mutes made on a previous release while it was rolled back to reach the
    // settings table (the notifications surface's `settings::reconcile`).
    // Best-effort.
    host.after_migrations().await;
    println!("serve: migrations done, initializing feature flags");
    init_feature_flags().await?;
    println!("serve: feature flags initialized, seeding app admins from env");
    seed_app_admins_from_env().await?;
    host.init_service_tokens().await?;
    println!("serve: app admins seeded, installing airway deployment tier");

    // airway's process-wide `GlobalConfig` (timeout / retries / user-agent /
    // TLS), from the singleton `airway_deployment_config` row. Installed once
    // here, at boot, rather than at the top of an airway run — because
    // `HttpConfig::default` and `RetryConfig::default` read a process-wide
    // `OnceLock`, so one install covers every connector this process builds,
    // including the ones that never go through a run: `POST /sources/discover`
    // (the create-pipeline wizard's table picker, which does connect to the
    // vendor) and the admin policy preview. Must precede
    // `create_web_application`, which mounts those routes and starts the
    // in-process worker fleet. Never fails boot — see `oxy_api_airway::boot`.
    host.install_airway_deployment_tier().await;
    println!("serve: airway deployment tier resolved, finding available port");

    // Now that OXY_CLICKHOUSE_* is set (either externally for `oxy serve` or
    // by `oxy start` once its ClickHouse container is ready), resolve the
    // observability backend and spawn the bridge that drains the span channel
    // into it. No-op when OXY_OBSERVABILITY_BACKEND is unset — the layer was
    // never installed and there's no receiver to drain.
    host.finalize_observability().await;

    // Detect whether any cloud auth provider is configured — used only to
    // surface an informational log when `--local` is requested with providers
    // present (the providers are ignored in local mode).
    let auth_configured = std::env::var("GOOGLE_CLIENT_ID").is_ok()
        || std::env::var("OKTA_CLIENT_ID").is_ok()
        || std::env::var("MAGIC_LINK_FROM_EMAIL").is_ok();

    // Tell `oxy-authn`'s built-in authenticator whether at least one provider
    // is configured in the parsed OxyConfig. Reads the YAML, not just the env
    // vars above (the YAML check is what `BuiltInAuthenticator` historically
    // used). Lifted here so `oxy-authn` can stay free of an `oxy` dep.
    //
    // In `--local` mode the authenticator must run guest-mode regardless of
    // what providers are configured — the local-mode router pins all callers
    // to the local guest user, and the customer-apps gates (which sit in the
    // shared public router, not the local-only protected stack) call
    // `BuiltInAuthenticator` directly without consulting `AuthState`. Without
    // this override they'd reject the implicit local-guest session and the
    // bundle's data hooks would 401 in `oxy start --local`.
    {
        let yaml_provider = !args.local && host.auth_provider_configured();
        oxy_authn::built_in::set_auth_configured(yaml_provider);
    }

    // Ensure `$OXY_STATE_DIR/workspaces/` exists, migrating the legacy
    // "projects" directory on first boot. The canonical on-disk layout is
    // owned by `oxy_shared::state_dir::workspace_root_path`.
    ensure_workspaces_dir();

    // Retrieve the global observability storage (if initialized) for the API handlers.
    let observability = oxy_observability::global::get_global().cloned();

    let _available_port = listen::find_available_port(args.host.clone(), args.port).await?;
    let mode = if args.local {
        if auth_configured {
            tracing::info!(
                "--local: ignoring configured auth providers — all requests will run as the local guest user"
            );
        }
        match resolve_local_workspace_path() {
            Ok(path) => {
                tracing::info!("Local mode: workspace resolved to {}", path.display());
            }
            Err(e) => {
                tracing::info!(
                    "local mode: no workspace found ({}), waiting for setup via web UI",
                    e
                );
            }
        }
        // Seed the local-mode organization + guest membership so the per-org
        // Airhouse provision flow works without a real org picker. Best-effort:
        // failures are logged but don't block startup (Airhouse may not even
        // be configured).
        if let Err(e) = crate::local_seed::ensure_local_org_seeded(LOCAL_WORKSPACE_ID).await {
            tracing::warn!("local-mode org seeding failed: {e}");
        }
        ServeMode::Local
    } else {
        ServeMode::Cloud
    };
    // Capture the mode process-wide so request-agnostic code (e.g. the app email
    // sender, which defaults to a browser preview locally instead of SES) can
    // read it without threading it through every call.
    oxy_shared::serve_mode::set_process_mode(mode);

    // Slack's background work (Socket Mode, the stale-row sweep) starts with
    // the other surface jobs, once the driver ports exist
    // (`serve_background::ServeBoot::start_surface_jobs`, depth agentic-4 B2).

    let shutdown_token = CancellationToken::new();
    let startup_cwd = std::env::current_dir().map_err(|e| {
        OxyError::RuntimeError(format!("Failed to resolve startup working directory: {e}"))
    })?;

    let disable_inprocess_workers = host.workers_disabled();
    tracing::info!(
        role = current_process_role().as_str(),
        in_process_workers = !disable_inprocess_workers,
        "serve: fleet config derived from OXY_ROLE (workers + global driver run \
         in-process for every role except `serve`; override with --no-workers / \
         OXY_DISABLE_INPROCESS_WORKERS / OXY_INPROC_GLOBAL_WORKER)"
    );
    // Loud, impossible-to-miss signal for the single-instance footgun: a node that
    // doesn't drain the queue leaves scheduled + manual jobs (and compiles)
    // queued forever unless another node drains them. Correct for a stateless
    // `serve` replica in a fleet; a mistake for a lone instance.
    if disable_inprocess_workers {
        tracing::warn!(
            role = current_process_role().as_str(),
            "serve: this node will NOT drain the agentic_task_queue — scheduled \
             and manual jobs, ELT, and compiles will NOT execute here. Correct \
             for a stateless `serve` replica when another OXY_ROLE=all/ide/worker \
             node drains the queue. For a SINGLE-instance deployment, run \
             OXY_ROLE=all (the default) or set OXY_INPROC_GLOBAL_WORKER=1 — \
             otherwise jobs sit queued forever."
        );
    }

    // The internal API server (auth-disabled :3001) is an internal-auth MIRROR of
    // the main app — internal callers and the agentic browser tests drive it — so
    // the host builds it over the SAME extracted surface crates as the main app.
    let internal = args.internal_port > 0;
    let (ServeApps { app, internal_app }, listen) = host
        .build_apps(ServeBuild {
            mode,
            enterprise: args.enterprise,
            observability,
            startup_cwd,
            shutdown_token: shutdown_token.clone(),
            disable_inprocess_workers,
            internal,
        })
        .await?;
    if !internal {
        println!("serve: internal port disabled (internal_port=0)");
    }

    println!("serve: starting application");
    listen::serve_application(listen.as_ref(), app, internal_app, args, shutdown_token).await
}

/// Fail fast if Airhouse vars are partially set.
fn check_airhouse_config() -> Result<(), OxyError> {
    use airhouse::{AirhouseConfig, REQUIRED_VARS};
    match AirhouseConfig::from_env() {
        AirhouseConfig::Enabled(cfg) => {
            tracing::info!(
                base_url = %cfg.base_url,
                wire_host = %cfg.wire_host,
                wire_port = cfg.wire_port,
                "Airhouse integration enabled"
            );
        }
        AirhouseConfig::Disabled => {
            tracing::info!("Airhouse integration not configured");
        }
        AirhouseConfig::Misconfigured => {
            return Err(OxyError::RuntimeError(format!(
                "Airhouse integration is partially configured — set ALL of the following or NONE:\n  {}",
                REQUIRED_VARS.join(", ")
            )));
        }
    }
    Ok(())
}

/// Ensure `$OXY_STATE_DIR/workspaces/` exists, migrating the legacy
/// "projects" directory on first boot.
fn ensure_workspaces_dir() {
    let state = get_state_dir();
    let legacy = state.join("projects");
    let root = state.join("workspaces");
    if legacy.exists()
        && !root.exists()
        && let Err(e) = std::fs::rename(&legacy, &root)
    {
        tracing::warn!(
            "Could not migrate workspaces directory {:?} → {:?}: {}",
            legacy,
            root,
            e
        );
    }
    std::fs::create_dir_all(&root).ok();
}

/// One-shot bootstrap: if `OXY_GLOBAL_ADMINS` is set, ensure each email is
/// present in the `app_admins` table. After this point the env var is
/// ignored — admins are managed through the OXY_OWNER admin UI. Safe to
/// re-run on every startup; existing rows are left alone.
async fn seed_app_admins_from_env() -> Result<(), OxyError> {
    let db = establish_connection()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("Failed to connect to database: {}", e)))?;
    oxy_custom_apps::auth::bootstrap_app_admins_from_env(&db, &*oxy_server_authz::enforcer())
        .await
        .map_err(|e| OxyError::RuntimeError(format!("app admin seed failed: {}", e)))?;
    Ok(())
}
