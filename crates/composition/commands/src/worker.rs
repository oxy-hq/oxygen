//! `oxy worker` — run an agentic worker process standalone.
//!
//! Counterpart to `oxy serve --no-workers`: HTTP frontends accept requests
//! and write to `agentic_task_queue`; one or more worker processes drain
//! the queue via the durable transport's `SELECT ... FOR UPDATE SKIP
//! LOCKED` claim path. The subcommand only adds the long-running process
//! that owns the orchestrator + driver loops — no HTTP surface beyond the
//! optional k8s probe port.
//!
//! **The worker drives runs (Phase 1).** It runs the same loops `oxy serve`
//! does — `drivers::recovery`'s latency worker and periodic
//! stranded-run tick — so scheduler-seeded and orphaned work executes on a
//! worker pod rather than on the node serving HTTP. It is an *additional*
//! driver: the request-time direct-drive still executes interactive submits
//! in-process on the node that accepted them, and removing that is Phase 2.
//! What the worker needs from its deployment to be useful (workspace paths on
//! disk, in particular) is in `internal-docs/worker-fleet.md`.
//!
//! See `internal-docs/worker-fleet.md` for full deployment guidance.
//!
//! ## Database connection
//!
//! Two auth modes are supported (controlled by `OXY_DATABASE_AUTH_MODE`):
//!
//! - **`password`** (default) — set `OXY_DATABASE_URL` to the full
//!   PostgreSQL connection string.
//! - **`iam`** — AWS RDS IAM auth; `OXY_DATABASE_URL` is **not** required.
//!   Set `OXY_DATABASE_HOST`, `OXY_DATABASE_NAME`, `OXY_DATABASE_USER`,
//!   `OXY_DATABASE_REGION`, and optionally `OXY_DATABASE_PORT` /
//!   `OXY_DATABASE_SSL_MODE` instead.
//!
//! Other env vars: `OXY_WORKER_MAX_INFLIGHT`,
//! `OXY_WORKER_RECOVERY_INTERVAL_SECS`, `OXY_WORKER_HEALTH_PORT`.
//!
//! The body, out of `oxy-server` with domain G-root-a part 2 (audit B7). What
//! it needs from the composition root (the boot steps, the worker runtime
//! over the binary's listener and run observers, the run drivers over
//! `agentic-pipeline`, the fleet jobs and the metrics route) comes in
//! through [`WorkerHost`], which `oxy-server` implements
//! (`commands::worker::WorkerComposition`). `oxy-server` keeps `main`, the
//! CLI parsing (`WorkerArgs`, whose doc comments are the `--help` text) and
//! the dispatch.

pub mod health;

use std::sync::Arc;
use std::time::Duration;

use agentic_core::task_router::TaskRouter;
use async_trait::async_trait;
use axum::Router;
use oxy_airconductor::crud::DeadLetterPorts;
use oxy_platform::db::{DatabaseAuthMode, IamConfig};
use oxy_shared::errors::OxyError;
use oxy_shared::theme::StyledText;
use sea_orm::DatabaseConnection;
use tokio::signal;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use self::health::WorkerHealthState;
use crate::boot::{BootHost, init_feature_flags};

/// Default cadence for the standalone-worker recovery loop. Same default the
/// in-process driver uses (`OXY_INPROC_GLOBAL_WORKER_INTERVAL_SECS`).
const DEFAULT_RECOVERY_INTERVAL_SECS: u64 = 30;

// The shutdown budget documented in `internal-docs/worker-fleet.md` (the
// `terminationGracePeriodSeconds` bullet's `reachable when` column, both
// "graceful shutdown takes…" troubleshooting rows) and in `metrics()`'s doc
// comment rest on ONE property: at the default recovery interval, `tick_once`
// short-circuits before touching the DB, so the 30s recovery drain is not
// reachable.
//
// It used to cover the 10s `release_queue_claims` too, because the transport
// `tick_once` built was the only thing in the process that minted
// `PROCESS_WORKER_ID`. That stopped being true when the worker started driving
// runs: the driver loops spawned in `run_worker` build a `DurableTransport` on
// the first run they pick up, at any interval. So the release is now
// unconditional and only the drain is gated — which is what the doc's table
// says, and why this assert still matters for one of the two terms rather than
// both.
//
// That property is `DEFAULT_RECOVERY_INTERVAL_SECS >= REAPER_INTERVAL`, and it
// currently holds at exact equality (30 >= 30) between two constants in
// DIFFERENT CRATES whose values were chosen for unrelated reasons — this one to
// match `OXY_INPROC_GLOBAL_WORKER_INTERVAL_SECS`, that one to pace the reaper.
// Raise `REAPER_INTERVAL` to 60, or take this default to 15 for the reason its
// own comment gives, and every one of those documents becomes silently wrong
// with nothing failing.
//
// So it is checked rather than coincidental.
//
// Compared in NANOS rather than `as_secs()`, so the assert tests the same
// predicate the runtime does: `tick_once` compares whole `Duration`s
// (`interval >= REAPER_INTERVAL`). `as_secs()` floors, so a `REAPER_INTERVAL`
// of 30_500 ms would satisfy `30 >= 30` here while the runtime comparison went
// false — the assert would pass, the short-circuit would stop firing, and the
// docs would go silently wrong. That is the exact failure this exists to catch,
// so it must not be reachable through the assert's own units.
//
// If this fires, the fix is to update the docs named above, not to bend the
// constant back.
const _: () = assert!(
    Duration::from_secs(DEFAULT_RECOVERY_INTERVAL_SECS).as_nanos()
        >= oxy_airconductor::background::REAPER_INTERVAL.as_nanos(),
    "DEFAULT_RECOVERY_INTERVAL_SECS must stay >= REAPER_INTERVAL. Update these \
     four before changing it: the terminationGracePeriodSeconds bullet's \
     `reachable when` table and both `graceful shutdown takes...` \
     troubleshooting rows in internal-docs/worker-fleet.md, and the metrics() \
     doc comment in crates/server/src/worker_metrics.rs. They all assume \
     tick_once short-circuits at the default interval"
);

/// The worst-case graceful shutdown the k8s recipe in
/// `internal-docs/worker-fleet.md` sizes `terminationGracePeriodSeconds`
/// against — all three terms, i.e. `--health-port` set AND a recovery interval
/// below `REAPER_INTERVAL`. The release runs after `drain_background` rather
/// than inside it, so the terms add.
///
/// Exists so the number the doc publishes is derived from the bounds rather
/// than transcribed from them. The gate above is checked; without this the
/// three MAGNITUDES were not, and changing any one of them would have left the
/// table, the `50` recommendation and the copy-paste manifest wrong with
/// nothing failing — the same enforcement-by-hope the gate assert replaced.
/// Summed in NANOS for the same reason the gate assert above compares nanos:
/// `as_secs()` floors, so summing truncated terms and then truncating the sum
/// would let any sub-second change slip through invisibly —
/// `HEALTH_JOIN_TIMEOUT = 5_500ms` still gives `5 + 30 + 10 = 45` while the
/// real bound is 45.5s. A derivation that floors is a transcription with extra
/// steps, which is exactly what this const exists not to be.
const WORST_CASE_SHUTDOWN: Duration = Duration::from_nanos(
    (RECOVERY_DRAIN_TIMEOUT.as_nanos()
        + HEALTH_JOIN_TIMEOUT.as_nanos()
        + RELEASE_CLAIMS_TIMEOUT.as_nanos()) as u64,
);

// If this fires, `internal-docs/worker-fleet.md` publishes a stale worst case
// and a `terminationGracePeriodSeconds` that no longer covers it. Fix the doc
// and the recommended TGP, not this line.
const _: () = assert!(
    WORST_CASE_SHUTDOWN.as_nanos() == Duration::from_secs(45).as_nanos(),
    "shutdown worst case changed. FOUR sites publish these magnitudes: the 45s \
     row and the 50s recommendation in internal-docs/worker-fleet.md's \
     terminationGracePeriodSeconds table; the metrics() doc comment in \
     crates/server/src/worker_metrics.rs; and the two troubleshooting rows \
     in worker-fleet.md that quote the drain log lines VERBATIM as grep \
     strings - those strings derive their numbers from these consts, so \
     changing one silently makes the runbook's grep miss. Update all four, \
     then update this assert"
);
const RECOVERY_INTERVAL_ENV: &str = "OXY_WORKER_RECOVERY_INTERVAL_SECS";
const HEALTH_PORT_ENV: &str = "OXY_WORKER_HEALTH_PORT";

/// `oxy worker`'s arguments, as the body reads them. Built by `oxy-server`
/// from its `WorkerArgs`, with the build identity it was compiled with.
#[derive(Debug, Clone)]
pub struct WorkerOptions {
    /// `--enterprise`.
    pub enterprise: bool,
    /// `--skip-migrations`.
    pub skip_migrations: bool,
    /// `--recovery-interval-secs`.
    pub recovery_interval_secs: Option<u64>,
    /// `--health-port`.
    pub health_port: Option<u16>,
    /// The binary's version (`CARGO_PKG_VERSION`) and commit (`GITHUB_SHA` at
    /// build time, else `unknown`), resolved by `oxy-server` so they name the
    /// build of the binary, not of this crate.
    pub version: &'static str,
    pub commit: &'static str,
}

/// What [`run_worker`] reads from the runtime [`WorkerHost::start_runtime`]
/// built (`oxy-server`'s `WorkerRuntime`).
pub trait RuntimeHandles: Send + Sync {
    /// The runtime's database connection.
    fn db(&self) -> &DatabaseConnection;
    /// The task router the runtime started (`PostgresTaskRouter`).
    fn router(&self) -> &Arc<dyn TaskRouter>;
}

/// What `oxy worker`'s body needs from the composition root beyond the shared
/// boot steps. Implemented by `oxy-server`; required, never an `Option`.
#[async_trait(?Send)]
pub trait WorkerHost: BootHost {
    /// Before anything is built: refuse a worker missing what its fleet relies
    /// on (the custom-app task kinds, the notifications seam, the fleet jobs),
    /// and install what the process reads globally (the singleton ticks,
    /// `ctx.math`'s decision runs).
    fn require_and_install(&mut self) -> Result<(), OxyError>;

    /// Start the worker runtime (`WorkerRuntime::start`): the database
    /// connection, the task router and the background jobs. Held until
    /// shutdown, and dropped last.
    async fn start_runtime(
        &self,
        shutdown: CancellationToken,
        worker_id: String,
    ) -> Result<Box<dyn RuntimeHandles>, OxyError>;

    /// What the reaper pre-pass ends a dead-lettered run through
    /// (`runtime_host::dead_letter_ports`), built at each pass that runs.
    fn dead_letter_ports(&self) -> fn() -> DeadLetterPorts;

    /// The run drivers this worker hosts (`drivers::recovery`'s loops, with
    /// `StartupPass::Skip`), over the runtime's state and the composition's
    /// custom-app task kinds.
    fn spawn_run_drivers(&mut self, runtime: &dyn RuntimeHandles, shutdown: &CancellationToken);

    /// The fleet jobs, on the runtime's database connection, gated on
    /// `OXY_INPROC_GLOBAL_WORKER` like the run drivers.
    fn start_fleet_jobs(&self, runtime: &dyn RuntimeHandles, shutdown: &CancellationToken);

    /// The `/metrics` route the health port serves beside the probes, with its
    /// own database connection.
    async fn metrics_router(
        &self,
        worker_id: &str,
        version: &'static str,
    ) -> Result<Router, OxyError>;
}

/// Entry point for `oxy worker`.
///
/// Bootstraps the orchestrator, logs config, then blocks on SIGINT/SIGTERM.
#[tracing::instrument(skip_all, fields(worker_id = tracing::field::Empty, version = tracing::field::Empty))]
pub async fn run_worker(
    args: WorkerOptions,
    mut host: Box<dyn WorkerHost>,
) -> Result<(), OxyError> {
    host.require_and_install()?;

    // The worker is a separate PROCESS, so `start_server_and_web_app`'s
    // registration does not reach it — and background work is where `notify`
    // will mostly be called from. Registering here keeps the boot log honest
    // about push in the process that will actually be sending it.
    // The notifications hooks: the inline transport, the run observers —
    // workers drive most global runs to their end, so their failures are
    // announced from here (`oxy.run_failed`), and an Ask answer someone asked to
    // hear about (`oxy.ask_finished`) and its questions (`oxy.ask_waiting`) —
    // and the push transports.
    if host.install_notifications()? {
        tracing::info!("no push transport configured — notifications are inbox-only");
    }

    // Same first line as `start_server_and_web_app`: the deployment config,
    // then the process role, which `oxy worker` declares as `Worker` when
    // `OXY_ROLE` is unset. Why that default, and why exactly once: the host's
    // `init_config_and_role` (`oxy-server`'s `commands/worker.rs`).
    let role = host.init_config_and_role()?;

    // The database URL, and the airway-pool settings that could only strand
    // work (`OXY_WORKER_POOL` / `OXY_AIRWAY_POOL`; `drivers::drive_policy`).
    check_worker_boot(role)?;
    // A worker is never the single process unless OXY_ROLE=all says so; its
    // secrets and custom-app files must come from state every node can read.
    // And it is never the guest-mode single process either: refuse without a
    // sign-in provider, as `serve` does for its fleet roles.
    host.check_process_env(role)?;

    // As at `oxy serve` boot: in Kubernetes, the master key from `server_keys`
    // (sealed by KMS), before and after migrations.
    host.load_master_key().await?;
    if args.skip_migrations || host.skip_migrations_requested() {
        tracing::info!("worker: skipping migrations (--skip-migrations or OXY_SKIP_MIGRATIONS)");
    } else {
        tracing::info!("worker: running database migrations");
        host.run_migrations(args.enterprise).await?;
        tracing::info!("worker: migrations complete");
    }
    // As at `oxy serve` boot: a key that cannot open this database's sealed
    // values is refused before the worker claims anything off the queue.
    host.load_master_key().await?;
    host.check_encryption_key().await?;
    // As at `oxy serve` boot: a rollback's mutes, into the settings table.
    host.after_migrations().await;
    // As at `oxy serve` boot: the feature-flag cache, with its refresh. The
    // worker runs flag-gated paths — the worker-fleet compile
    // (`compile_config_gate`) — and an unloaded cache reads every flag
    // at its registry default, so the rollout gates would stay off here while
    // the admin page said they were on. Fail-fast for the same reason serve
    // does; the refresh is what lets a flag flipped later reach the fleet.
    tracing::info!("worker: initializing feature flags");
    init_feature_flags().await?;

    // airway's process-wide `GlobalConfig`, from the singleton
    // `airway_deployment_config` row — installed once here rather than at the
    // top of each airway run, so it also covers any connector this process
    // builds outside a run. A standalone worker drains `TaskSpec::Airway` off
    // the queue, so it is one of the three entry points that can build a
    // source connector; see `oxy_api_airway::boot` for the full roster. Never
    // fails boot: a malformed row is a warning here and a legible run failure
    // where the operator can see it.
    host.install_airway_deployment_tier().await;

    // Wire the product observability store, as `start_server_and_web_app`
    // does. `main` installs the `SpanCollectorLayer` for this command too
    // whenever `OXY_OBSERVABILITY_BACKEND` is set, and parks its receiver
    // until someone calls `finalize`. Nobody did here, so on every worker pod:
    //
    //   - the span channel was never drained. It is unbounded, and the
    //     latency worker closes a `driver_tick` span every poll (300ms in
    //     dev and prod), so it grew for the life of the pod: ~10 MiB/h of
    //     RSS from 0.5.145 on, until the 1 GiB limit OOM-killed it.
    //   - the custom-app sinks were never installed, so `record_event` and
    //     `record_logs` were no-ops: no `custom_app_events` / `custom_app_logs`
    //     row for any function invocation the worker ran.
    //   - the global store stayed unset, so agentic runs driven here recorded
    //     no metric usage either.
    //
    // Before `WorkerRuntime::start` and the run drivers, so the sinks exist
    // before the first invocation this process can run. `OXY_CLICKHOUSE_*`
    // comes from the pod spec, so unlike `oxy start` nothing has to boot first.
    host.finalize_observability().await;

    let max_inflight = read_max_inflight();
    let recovery_interval = resolve_recovery_interval(args.recovery_interval_secs);
    let health_port = resolve_health_port(args.health_port);
    let db_host = mask_db_url();
    let version = args.version;
    let commit = args.commit;
    let worker_id = compute_worker_id();

    // Record on the current tracing span so child spans inherit the
    // identifier without re-passing it everywhere.
    let span = tracing::Span::current();
    span.record("worker_id", worker_id.as_str());
    span.record("version", version);

    tracing::info!(
        worker_id = worker_id.as_str(),
        worker_version = version,
        commit = commit,
        max_inflight,
        recovery_interval_secs = recovery_interval.as_secs(),
        health_port = ?health_port,
        db_host = %db_host,
        "worker: starting standalone worker process"
    );
    println!(
        "{} {} {}",
        "Oxy worker starting".text(),
        format!("(v{version}, commit {commit})").secondary(),
        format!("[id={worker_id} max_inflight={max_inflight}]").tertiary(),
    );

    let shutdown = CancellationToken::new();
    let runtime = host
        .start_runtime(shutdown.clone(), worker_id.clone())
        .await?;

    let health_state = WorkerHealthState::new(version, worker_id.clone());
    let recovery_alive = health_state.recovery_alive_handle();
    let router_connected = health_state.router_connected_handle();
    // Router is connected once `WorkerRuntime::start` returns; record it.
    router_connected.store(true, std::sync::atomic::Ordering::Relaxed);

    // Reaper pre-pass loop. Narrow by design — it only runs `run_reaper` at a
    // faster-than-default cadence, and short-circuits entirely at the default
    // interval (see `tick_once`). The actual run-driving is `spawn_run_drivers`
    // just below; this loop stays separate because `/readyz` and the shutdown
    // drain are keyed on it.
    recovery_alive.store(true, std::sync::atomic::Ordering::Relaxed);
    let recovery_handle = spawn_recovery(
        runtime.as_ref(),
        host.dead_letter_ports(),
        shutdown.clone(),
        recovery_interval,
    );

    // Phase 1 of moving execution off the app node: the worker now runs the
    // same per-workspace driving loops `oxy serve` does — the latency worker
    // (`queued scope_owned = false` rows, sub-second) and the periodic
    // stranded-run tick — instead of relying on an HTTP node to drive
    // everything. It is an ADDITIONAL driver, not a replacement: the
    // request-time direct-drive (`spawn_airway_run_drive`) is untouched and
    // still executes interactive submits on the node that accepted them.
    // Dropping it is Phase 2, and that ordering is not stylistic — the
    // previous attempt inverted it (made runs Global, removed direct-drive,
    // with nothing draining the queue) and had to be reverted in 54355b198.
    //
    // `StartupPass::Skip` is the one thing that is NOT a copy of the serve
    // path, and it is load-bearing; see `StartupPass` for the full argument.
    // Short version: the one-shot pass selects on the driver lease alone, and
    // direct-drive never takes that lease, so a worker restart would re-drive
    // whatever the app node happens to be running.
    //
    // A worker fleet only exists in a deployment that has a `workspaces` table
    // to enumerate, and the driver enumerates it. Local development runs the
    // production path (`oxy serve --enterprise`), so this is also what a local
    // split-fleet box wants.
    //
    // Turn it off with `OXY_INPROC_GLOBAL_WORKER=0` — the same switch that
    // governs the loops inside `oxy serve`, and the kill switch if a fleet
    // needs to be put back to reaper-only behaviour without a rollback.
    host.spawn_run_drivers(runtime.as_ref(), &shutdown);

    // The fleet jobs (storage sweeper, usage-backfill sweep, bucket lifecycle
    // check, audit chain-head anchor). They used to run only on the singleton
    // `ide` pod, which prod scaled to zero; every worker replica starts them
    // now, and each claims its interval in `fleet_job_claims`, so the fleet runs
    // each once per interval. Same gate as the run drivers above, so
    // `OXY_INPROC_GLOBAL_WORKER=0` stops both. The airway pool starts none:
    // they are not airway work, and its role has no S3-wide access.
    start_fleet_jobs(host.as_ref(), runtime.as_ref(), &shutdown);

    // Optional health probe + Prometheus metrics server (off unless
    // --health-port / OXY_WORKER_HEALTH_PORT is set). Metrics share the
    // same listener as the probes — one tiny axum router with three
    // routes. HPA scrapes outstanding work (`oxy_queue_depth_queued` +
    // `oxy_queue_depth_claimed`) against `oxy_worker_capacity`.
    let health_handle = match health_port {
        Some(port) => {
            let metrics = host.metrics_router(&worker_id, version).await?;
            Some(health::spawn(port, health_state, Some(metrics), shutdown.clone()).await?)
        }
        None => None,
    };

    // Block until a shutdown signal arrives, then cascade.
    wait_for_shutdown_signal().await;
    tracing::info!(
        worker_id = worker_id.as_str(),
        "worker: shutdown signal received, cancelling outstanding tasks"
    );
    println!("{}", "Oxy worker shutting down".text());

    // Close the claim path before anything else. The release below flips rows
    // `claimed -> queued`, which fires the queue's NOTIFY trigger and wakes
    // this process's own workers; without this gate they re-claim what we just
    // released and the process exits holding it with the budget charged.
    oxy_airconductor::transport::begin_shutdown();

    shutdown.cancel();
    recovery_alive.store(false, std::sync::atomic::Ordering::Relaxed);

    drain_background(recovery_handle, health_handle).await;

    // Give back every durable-queue claim this process holds so a successor
    // can pick the work up immediately, budget-neutral. Placed after the
    // background drain (the recovery loop and health server are joined there)
    // and before `drop(runtime)`, which drops the DB connection the release
    // needs.
    //
    // `drain_background` is not a barrier on task *execution* — it waits on
    // the recovery loop and the health server, neither of which runs queued
    // tasks. The guarantee that matters is the `begin_shutdown` above: no new
    // claims from here on. A task still finishing when its row returns to
    // `queued` is handled by the driver-lease CAS and the heartbeat's
    // ownership predicate, not by ordering here.
    //
    // Deliberately NOT `worker_id` (that's `compute_worker_id()`, a
    // display-only `{host}@{pid}` string used for logs/health/metrics).
    // Actual queue claims are written by `DurableTransport` under the process
    // worker identity (`{env}·{host}·{short}`) — the two ids differ, and
    // releasing against the wrong one silently matches zero rows.
    release_queue_claims(runtime.db()).await;

    // Dropping `runtime` releases router + background-job handles.
    drop(runtime);
    tracing::info!(
        worker_id = worker_id.as_str(),
        "worker: graceful shutdown complete"
    );
    println!("{}", "Oxy worker stopped".success());
    Ok(())
}

/// Spawn the periodic recovery loop. Returns the join handle so the caller
/// can drain it on shutdown.
fn spawn_recovery(
    runtime: &dyn RuntimeHandles,
    dead_letter_ports: fn() -> DeadLetterPorts,
    shutdown: CancellationToken,
    interval: Duration,
) -> JoinHandle<()> {
    let db = runtime.db().clone();
    let router = runtime.router().clone();
    tokio::spawn(async move {
        run_recovery_loop(db, router, dead_letter_ports, shutdown, interval).await;
    })
}

/// Bound on joining the recovery loop during shutdown. Term 1 of 3 in the
/// budget `internal-docs/worker-fleet.md` publishes as
/// `terminationGracePeriodSeconds`; see `WORST_CASE_SHUTDOWN` near the top of
/// this file, whose assert pins the sum of all three.
const RECOVERY_DRAIN_TIMEOUT: Duration = Duration::from_secs(30);

/// Bound on joining the optional health server during shutdown. Term 2 of 3.
/// Only present when `--health-port` is set.
const HEALTH_JOIN_TIMEOUT: Duration = Duration::from_secs(5);

/// Wait for the recovery loop (and optional health server) to drain after
/// the umbrella token is cancelled. We bound the wait so a stuck task can't
/// keep the process alive forever.
async fn drain_background(recovery_handle: JoinHandle<()>, health_handle: Option<JoinHandle<()>>) {
    let drain_deadline = RECOVERY_DRAIN_TIMEOUT;
    match tokio::time::timeout(drain_deadline, recovery_handle).await {
        Ok(Ok(())) => tracing::info!("worker: recovery loop drained cleanly"),
        Ok(Err(e)) => tracing::warn!(error = ?e, "worker: recovery loop join failed"),
        Err(_) => tracing::warn!(
            "worker: recovery loop did not drain within {}s; abandoning",
            drain_deadline.as_secs()
        ),
    }
    if let Some(handle) = health_handle {
        match tokio::time::timeout(HEALTH_JOIN_TIMEOUT, handle).await {
            Ok(Ok(())) => tracing::info!("worker: health server drained cleanly"),
            Ok(Err(e)) => tracing::warn!(error = ?e, "worker: health server join failed"),
            Err(_) => tracing::warn!(
                "worker: health server did not drain within {}s; abandoning",
                HEALTH_JOIN_TIMEOUT.as_secs()
            ),
        }
    }
}

/// How long [`release_queue_claims`] waits for the database before giving up.
///
/// Matches `oxy serve`'s `SHUTDOWN_HOOK_TIMEOUT` and for the same reason: a
/// *wedged* database (a down one fails fast) must never be why this pod
/// outlives its Kubernetes termination grace period and gets SIGKILLed —
/// which would skip the release entirely, the opposite of what it is for.
/// The shared pool IS bounded:
/// `establish_connection` sets `.connect_timeout(CONNECT_TIMEOUT)` (10s) and
/// `.acquire_timeout(ACQUIRE_TIMEOUT)` (30s) — `infrastructure/platform/src/db/client.rs`.
/// So without this constant the wait would be 30s per acquire, not unbounded.
/// 30s is still too long, which is why the bound stays: it is triple the 10s
/// this constant promises the termination grace period, and the mark + drain
/// pair compounds it (next paragraph). The justification is the budget, not
/// the absence of any other cap.
///
/// **One budget for the whole sequence, not one per call.** `recovery.rs`'s
/// `spawn_shutdown_hook` gets this for free — its mark-then-drain sequence
/// sits inside the *outer* `SHUTDOWN_HOOK_TIMEOUT` that already wraps the
/// whole hook body. `release_queue_claims` has no such outer bound (it is
/// awaited directly from `run_worker`, not spawned-and-timed the way the HTTP
/// hook is), so it wraps the mark + drain pair in a single
/// `RELEASE_CLAIMS_TIMEOUT` itself. Timing each call separately would let
/// worst-case shutdown take up to 20s — double what this constant documents
/// and promises the Kubernetes termination grace period.
///
/// **Term 3 of 3** in the shutdown budget `internal-docs/worker-fleet.md`
/// publishes; `WORST_CASE_SHUTDOWN` near the top of this file asserts the sum,
/// so changing this value fails the build until the doc is updated too.
const RELEASE_CLAIMS_TIMEOUT: Duration = Duration::from_secs(10);

/// Release every durable-queue claim this process holds back to the queue,
/// budget-neutral (`claim_count` is decremented, not charged) — the
/// standalone-worker counterpart to `oxy serve`'s `spawn_shutdown_hook`. A
/// rolling deploy evicts exactly this process, so a bounced task must not
/// exhaust `max_claims` and dead-letter despite never failing.
///
/// **Live as of the run-driving change.** This was forward-looking wiring
/// while `oxy worker` claimed nothing; now the driver loops spawned in
/// [`run_worker`] build a `DurableTransport` and claim on the first run they
/// pick up, so the mark + drain below has real rows to move on every eviction.
/// It also no longer depends on the recovery interval: a claim can exist at any
/// interval, so the `reachable when` cell for this row in
/// `internal-docs/worker-fleet.md` is `always`.
///
/// Best-effort and bounded: an error or a timeout degrades to the pre-existing
/// behaviour (the reaper reclaims the claim once its visibility timeout
/// expires), never a failed or hung shutdown.
async fn release_queue_claims(db: &sea_orm::DatabaseConnection) {
    // Lazily minted, so asking for the id unconditionally would forge a fresh
    // one in a process that never built a `DurableTransport` and issue a
    // guaranteed-zero-row UPDATE against a database that may be exactly what
    // is making shutdown slow. `None` means this process never claimed.
    let Some(worker_id) = oxy_airconductor::transport::process_worker_id_if_initialized() else {
        return;
    };

    // Tracks how far the sequence got, so a timeout can report "marked but
    // not drained" rather than a generic "something timed out" — an operator
    // reading the log needs to know whether the orphaned-root marking landed
    // before the DB went unresponsive.
    let mut marked_roots = false;

    let sequence = async {
        // Order matters: `mark_released_roots_global` matches on this
        // worker's `worker_id` + `queue_status = 'claimed'`, and the drain
        // below clears both. Run it first so an orphaned workflow/airway root
        // becomes visible to the global claim path instead of waiting for a
        // process restart — see `mark_released_roots_global`'s doc comment
        // for why this is gated to `workflow`/`airway` and roots only.
        match oxy_airconductor::crud::mark_released_roots_global(db, worker_id).await {
            Ok(0) => {}
            Ok(marked) => tracing::info!(
                target: "worker.recovery",
                marked,
                worker_id,
                "graceful shutdown: made orphaned roots globally recoverable"
            ),
            Err(e) => tracing::warn!(
                target: "worker.recovery",
                error = %e,
                worker_id,
                "graceful shutdown: failed to mark roots global"
            ),
        }
        marked_roots = true;

        // Drained rather than released once: a claim in flight when the
        // shutdown gate closed can land after the first pass. Bounded at 3
        // passes, stopping on the first empty one.
        match oxy_airconductor::crud::drain_claims_for_worker(db, worker_id).await {
            Ok(0) => {}
            Ok(released) => tracing::info!(
                target: "worker.recovery",
                released,
                worker_id,
                "graceful shutdown: released claims back to the queue"
            ),
            Err(e) => tracing::warn!(
                target: "worker.recovery",
                error = %e,
                worker_id,
                "graceful shutdown: failed to release claims; the reaper will \
                 reclaim them after the visibility timeout"
            ),
        }
    };

    if tokio::time::timeout(RELEASE_CLAIMS_TIMEOUT, sequence)
        .await
        .is_err()
    {
        if marked_roots {
            tracing::warn!(
                target: "worker.recovery",
                timeout_secs = RELEASE_CLAIMS_TIMEOUT.as_secs(),
                worker_id,
                "graceful shutdown: timed out draining claims after marking \
                 roots global; undrained claims will be reclaimed by the \
                 reaper after the visibility timeout"
            );
        } else {
            tracing::warn!(
                target: "worker.recovery",
                timeout_secs = RELEASE_CLAIMS_TIMEOUT.as_secs(),
                worker_id,
                "graceful shutdown: timed out before marking roots global; \
                 neither the mark nor the drain ran to completion — orphaned \
                 roots stay scoped and claims stay held until the next \
                 recovery pass or the reaper's visibility timeout"
            );
        }
    }
}

/// Periodic reaper tick. **Not** the run driver — that is
/// `spawn_run_drivers` in [`run_worker`], which spawns
/// `drivers::recovery`'s loops. This one exists only to run
/// `run_reaper` faster than the background reaper's own cadence when an
/// operator asks for it, and no-ops otherwise; see [`tick_once`].
///
/// Kept as a separate loop rather than folded into the driver because
/// `/readyz` (`recovery_alive`) and the bounded shutdown drain
/// ([`RECOVERY_DRAIN_TIMEOUT`]) are both keyed on its join handle.
#[tracing::instrument(skip_all, fields(interval_secs = interval.as_secs()))]
async fn run_recovery_loop(
    db: sea_orm::DatabaseConnection,
    router: Arc<dyn agentic_core::task_router::TaskRouter>,
    dead_letter_ports: fn() -> DeadLetterPorts,
    shutdown: CancellationToken,
    interval: Duration,
) {
    tracing::info!(
        target: "worker.recovery",
        interval_secs = interval.as_secs(),
        "recovery loop started"
    );
    // Run one tick up-front so /readyz becoming true means recovery has
    // already executed at least once, not "is scheduled to". Without this,
    // a 30s default interval means /readyz turns true at T+0 but the first
    // reaper pass doesn't fire until T+30.
    tokio::select! {
        _ = shutdown.cancelled() => {
            tracing::info!(target: "worker.recovery", "recovery loop: shutdown before first tick");
            return;
        }
        _ = tick_once(&db, &router, dead_letter_ports, interval) => {}
    }
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => {
                tracing::info!(target: "worker.recovery", "recovery loop: shutdown");
                return;
            }
            _ = tokio::time::sleep(interval) => {
                tick_once(&db, &router, dead_letter_ports, interval).await;
            }
        }
    }
}

/// One reaper pass, conditionally.
///
/// The pass is skipped when the recovery interval is >= the background
/// reaper's own interval — running both at the same cadence is pure churn
/// against `agentic_task_queue`. Short `--recovery-interval-secs` still gets
/// the benefit (e.g. `--recovery-interval-secs 5` for incident triage). At the
/// default interval this function therefore returns before touching the DB,
/// which is the property the shutdown budget documented at the top of this
/// file used to rest on for BOTH its terms.
///
/// It now rests on it for one. Driving runs means claiming queue rows, so
/// `release_queue_claims` has real work to do on every shutdown regardless of
/// this interval — the `reachable when` column in
/// `internal-docs/worker-fleet.md`'s `terminationGracePeriodSeconds` table
/// says `always` for that row now. The recovery-drain term is still gated
/// here, because this early return is still "return from `tick_once`" rather
/// than "skip the reaper pre-pass".
async fn tick_once(
    db: &sea_orm::DatabaseConnection,
    router: &Arc<dyn agentic_core::task_router::TaskRouter>,
    dead_letter_ports: fn() -> DeadLetterPorts,
    interval: Duration,
) {
    if interval >= oxy_airconductor::background::REAPER_INTERVAL {
        // Background reaper already runs at >= the same cadence; calling
        // it again here just duplicates writes against agentic_task_queue.
        return;
    }
    let transport = oxy_airconductor::transport::DurableTransport::with_router(
        db.clone(),
        router.clone(),
        None,
        &dead_letter_ports(),
    );
    let reaped = transport.run_reaper().await.total();
    if reaped > 0 {
        tracing::info!(
            target: "worker.recovery",
            count = reaped,
            "reaper pre-pass: freed stale queue entries"
        );
    }
}

/// [`require_database_url`], then the airway-pool settings that can only
/// strand work (`drivers::drive_policy::check_pools`).
fn check_worker_boot(role: oxy_shared::fleet_role::Role) -> Result<(), OxyError> {
    require_database_url()?;
    crate::drivers::drive_policy::refuse_stranding_pools(role)
}

/// The fleet jobs, unless this worker is the airway pool
/// (`drivers::drive_policy::Duties::fleet_jobs`).
fn start_fleet_jobs(
    host: &dyn WorkerHost,
    runtime: &dyn RuntimeHandles,
    shutdown: &CancellationToken,
) {
    use crate::drivers::drive_policy::{Pools, duties_for};
    let role = oxy_shared::fleet_role::current_process_role();
    if duties_for(role, Pools::current()).fleet_jobs {
        host.start_fleet_jobs(runtime, shutdown);
    } else {
        tracing::info!(
            "worker: airway pool (OXY_WORKER_POOL=airway) — fleet jobs are left to the general workers"
        );
    }
}

/// Validate that the environment has everything needed to open the database
/// connection.  The check is auth-mode-aware:
///
/// - `password` mode (default): `OXY_DATABASE_URL` must be set.
/// - `iam` mode: delegates to [`IamConfig::from_env`] which validates all
///   required vars including port format and ssl-mode values.
///
/// Using the canonical platform validators keeps this guard in sync with
/// the actual connection layer automatically.
pub fn require_database_url() -> Result<(), OxyError> {
    match DatabaseAuthMode::from_env()? {
        DatabaseAuthMode::Iam => IamConfig::from_env().map(|_| ()),
        DatabaseAuthMode::Password => {
            if std::env::var("OXY_DATABASE_URL").is_err() {
                return Err(OxyError::RuntimeError(
                    "OXY_DATABASE_URL environment variable is required.\n\n\
                     Set it to the same PostgreSQL connection string your `oxy serve`\n\
                     frontend uses — the worker process and the HTTP server must share\n\
                     one queue (and therefore one Postgres database).\n\n\
                     Alternatively, set OXY_DATABASE_AUTH_MODE=iam and supply the\n\
                     individual OXY_DATABASE_HOST / NAME / USER / REGION vars."
                        .to_string(),
                ));
            }
            Ok(())
        }
    }
}

fn read_max_inflight() -> usize {
    std::env::var(oxy_airconductor_worker::worker::MAX_INFLIGHT_ENV)
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(oxy_airconductor_worker::worker::DEFAULT_MAX_INFLIGHT)
}

fn resolve_recovery_interval(arg: Option<u64>) -> Duration {
    let secs = arg
        .or_else(|| {
            std::env::var(RECOVERY_INTERVAL_ENV)
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
        })
        .filter(|&n| n > 0)
        .unwrap_or(DEFAULT_RECOVERY_INTERVAL_SECS);
    Duration::from_secs(secs)
}

/// Resolve the health probe port: CLI flag wins, then env var, then None.
/// Unparsable env values quietly fall through to `None` instead of
/// crashing the worker on startup — health probes are optional.
fn resolve_health_port(arg: Option<u16>) -> Option<u16> {
    if let Some(port) = arg {
        return Some(port);
    }
    std::env::var(HEALTH_PORT_ENV)
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
}

/// Stable per-process worker identifier used as a structured log field on
/// the startup banner, shutdown logs, and `#[tracing::instrument]` spans.
///
/// Format: `{hostname}@{pid}`. We do not pull in the `hostname` crate; the
/// `HOSTNAME` env var is set on virtually every container runtime (k8s,
/// docker, systemd) and the fallback `"unknown"` is fine for the local
/// dev case. This is an instance identifier, not PII.
fn compute_worker_id() -> String {
    let host = std::env::var("HOSTNAME").unwrap_or_else(|_| "unknown".to_string());
    format!("{host}@{}", std::process::id())
}

/// Return a safe-to-log database identifier.
///
/// - `password` mode: strips the password from `OXY_DATABASE_URL`.
/// - `iam` mode: formats `host/database` from the individual IAM vars since
///   there is no URL to parse.
fn mask_db_url() -> String {
    if DatabaseAuthMode::from_env().ok() == Some(DatabaseAuthMode::Iam) {
        let host = std::env::var("OXY_DATABASE_HOST").unwrap_or_else(|_| "<unset>".to_string());
        let db = std::env::var("OXY_DATABASE_NAME").unwrap_or_else(|_| "<unset>".to_string());
        return format!("{host}/{db} (IAM)");
    }
    mask_db_url_str(&std::env::var("OXY_DATABASE_URL").unwrap_or_default())
}

/// Internal helper: pure function over a URL string so tests don't have to
/// mutate process env.
fn mask_db_url_str(raw: &str) -> String {
    match url::Url::parse(raw) {
        Ok(mut u) => {
            // We never log the password — overwrite if present.
            if u.password().is_some() {
                let _ = u.set_password(Some("***"));
            }
            u.to_string()
        }
        Err(_) => "<invalid OXY_DATABASE_URL>".to_string(),
    }
}

async fn wait_for_shutdown_signal() {
    // Force-exit watcher: any second SIGINT arriving while we're draining
    // (or even before the first signal fires) kills the process. Spawning
    // this *before* the wait — rather than inside the same function as a
    // child task that leaks across drains — keeps shutdown reentrant and
    // makes the test-only signal path easier to reason about.
    let _force_exit: JoinHandle<()> = tokio::spawn(async {
        // Wait for the first Ctrl+C to arm the watcher, then wait again for
        // a second one. The first wait deliberately races with the primary
        // shutdown handler below; whichever fires first, the watcher only
        // exits the process on the *second* Ctrl+C.
        if signal::ctrl_c().await.is_err() {
            return;
        }
        if signal::ctrl_c().await.is_err() {
            return;
        }
        tracing::warn!("worker: second shutdown signal, forcing exit");
        std::process::exit(1);
    });

    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {
            tracing::info!("worker: SIGINT received");
        }
        _ = terminate => {
            tracing::info!("worker: SIGTERM received");
        }
    }
}

#[cfg(test)]
mod tests;
