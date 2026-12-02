//! Background startup recovery for in-flight agentic runs.
//!
//! `cleanup_stale_runs` (called from `oxy-app`'s `new_agentic_state`)
//! only transitions interrupted runs to `task_status = "needs_resume"`. The
//! runs themselves are not re-driven until the startup pass
//! ([`DriverHost::resume_active_runs`], `agentic_pipeline::recovery::
//! recover_active_runs`) rebuilds a `PlatformContext` per workspace, and hands
//! it to the pipeline's recovery entry point.
//!
//! `oxy-server`'s `drivers::recovery` until domain G-root-a (2026-12-01): the
//! loops moved here, and what they call at tier 3 (`agentic-pipeline`, the
//! surfaces' task registry and run resolver) comes in through
//! [`DriverHost`], which `oxy-server` implements and keeps beside the
//! registry it builds.
//!
//! Spawned in the background so the HTTP listener can start binding while
//! recovery is still in progress — a stuck workspace should not keep the
//! server from serving healthchecks.

use std::sync::Arc;

use agentic_runtime::agentic_state::AgenticState;
use agentic_runtime::drive_policy::DrivePolicy;
use agentic_runtime::state::RuntimeState;
use sea_orm::{DatabaseConnection, EntityTrait};

use oxy_app_core::preagg_cache_ctx::PreaggCacheCtx;
// The driver's context builders, `oxy-workspace-runtime`'s `driver_ctx` since
// decompose W6b (2026-11-23).
use oxy_workspace_runtime::driver_ctx::worker_ctx;
use oxy_workspace_runtime::driver_ctx::{build_commit_compile_ctx, build_local_project_ctx};

// What the loops call at tier 3, handed in by the composition root, shared by
// every driver loop this process runs (it holds the custom-app task kinds and
// the driver ports the registry is built from).
use super::host::{DriverHost, PeriodicTick, RecoverArgs};
use oxy_shared::serve_mode::{LOCAL_WORKSPACE_ID, ServeMode};

/// Handles for the hooks spawned by [`spawn_shutdown_hook`], so the serve
/// command can wait for them before the process exits.
///
/// A process-lifetime registry rather than a value threaded through the
/// router return type, deliberately: `api_router` already returns a tuple
/// consumed at nine call sites (most of them tests), and
/// `serve_application` (`oxy-server`'s `commands/serve.rs`) — the only place that
/// owns the shutdown wait — never sees the `AgenticState` the hook is built
/// from. Threading a third element through would be six signature changes to
/// move a value whose lifetime is the process anyway, which is exactly what
/// the shutdown token itself already is. (Since decompose BL-W the hooks are
/// spawned and registered by `serve`'s boot, `oxy-server`'s
/// `commands::serve_background`, not by the router builders.)
static SHUTDOWN_HOOKS: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>> =
    std::sync::Mutex::new(Vec::new());

/// How long [`await_shutdown_hooks`] waits before giving up on the hooks.
///
/// Well inside a default Kubernetes 30s termination grace period, so a slow
/// or wedged database can never be the reason a pod gets SIGKILLed.
const SHUTDOWN_HOOK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// How long the shutdown hook waits for cancelled direct drives to release
/// their driver leases. Well inside [`SHUTDOWN_HOOK_TIMEOUT`], which also has
/// to cover the queue releases after it.
const DIRECT_DRIVE_UNWIND_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Spawn the graceful-shutdown hook. Returns immediately.
///
/// When `agentic_state.shutdown_token` is cancelled (the serve command
/// forwards SIGINT/SIGTERM into it), mark every active run as `"shutdown"`
/// and signal their cancel channels, then release this process's durable
/// queue claims. Runs with `task_status = "shutdown"` are picked up by
/// the startup pass (`recover_active_runs`) on the next startup, so this is the resumable
/// counterpart to the `"cancelled"` state set by user-initiated cancel.
///
/// The claim release happens here, in `oxy-app`, rather than inside
/// `RuntimeState::shutdown_all` — `agentic-runtime`'s `lifecycle/` sub-layer
/// (which owns `shutdown_all`) must have zero deps on its own `orchestrator/`
/// sub-layer (see `crates/agentic/runtime/CLAUDE.md`), but `oxy-app` may
/// legitimately import both, so this is where the two halves of "shut this
/// process down" are stitched back together.
///
/// The handle is registered in [`SHUTDOWN_HOOKS`]; call
/// [`await_shutdown_hooks`] on the way out of `serve` so the release
/// actually lands instead of racing process exit.
pub fn spawn_shutdown_hook(agentic_state: Arc<AgenticState>) {
    let token = agentic_state.shutdown_token.clone();
    let runtime = agentic_state.runtime.clone();
    let db = agentic_state.db.clone();
    let handle = tokio::spawn(async move {
        token.cancelled().await;

        // Close the claim path FIRST, before anything else touches the queue.
        // The release below flips rows `claimed -> queued`, which fires the
        // NOTIFY trigger and wakes this process's own workers; without this
        // they would re-claim what we just released and die holding it. This
        // is the only ordering guarantee here, and it is one we establish
        // ourselves rather than inherit from `shutdown_all`.
        agentic_runtime::transport::begin_shutdown();

        let count = runtime.shutdown_all(&db).await;
        if count > 0 {
            tracing::info!(
                target: "recovery",
                count,
                "graceful shutdown: marked active runs resumable"
            );
        }
        // Give the cancelled direct drives a moment to unwind: each releases
        // its own driver lease on the way out, so the successor's first
        // startup pass resumes those `shutdown` runs at boot. A drive still
        // running past the wait keeps its lease (it lapses within the TTL)
        // — releasing it here would let a peer re-drive a live run.
        let still_held = agentic_runtime::lifecycle::driver_lease::await_held_leases_released(
            DIRECT_DRIVE_UNWIND_WAIT,
        )
        .await;
        if still_held > 0 {
            tracing::info!(
                target: "recovery",
                still_held,
                "graceful shutdown: direct drives still unwinding; their leases lapse within the TTL"
            );
        }

        // Give back every durable-queue claim this process holds so a
        // successor can pick the work up immediately, budget-neutral.
        //
        // Note what this is NOT: `shutdown_all` fires cancel channels
        // fire-and-forget (`tx.send(true).ok()`, no join), so a task that was
        // mid-execution may still be running when its row goes back to
        // `queued`. There is no completion barrier here, and the correctness
        // of that is owned elsewhere — the `try_acquire_driver` CAS prevents
        // double-drive, and the heartbeat's `worker_id`/`claimed` predicate
        // stops a still-ticking heartbeat from re-stamping a row we no longer
        // hold. What the `begin_shutdown` above guarantees is narrower and
        // sufficient: nothing in this process claims *new* work from here on.
        //
        // `process_worker_id_if_initialized` rather than `process_worker_id`:
        // the id is lazily minted, so asking for it here in a process that
        // never built a `DurableTransport` would forge a fresh id and issue a
        // guaranteed-zero-row UPDATE. `None` means we never claimed anything.
        let Some(worker_id) = agentic_runtime::transport::process_worker_id_if_initialized() else {
            return;
        };

        // Order matters: `mark_released_roots_global` matches on this
        // worker's `worker_id` + `queue_status = 'claimed'`, and the drain
        // below clears both (`worker_id -> NULL`, status -> `queued`). Run it
        // first so an orphaned workflow/airway root becomes visible to the
        // global claim path instead of waiting for a process restart — see
        // `mark_released_roots_global`'s doc comment for why this is gated to
        // `workflow`/`airway` and roots only.
        match agentic_runtime::crud::mark_released_roots_global(&db, worker_id).await {
            Ok(0) => {}
            Ok(marked) => tracing::info!(
                target: "recovery",
                marked,
                worker_id,
                "graceful shutdown: made orphaned roots globally recoverable"
            ),
            Err(e) => tracing::warn!(
                target: "recovery",
                error = %e,
                worker_id,
                "graceful shutdown: failed to mark roots global"
            ),
        }

        // `drain_claims_for_worker` rather than a single release pass: a worker
        // that cleared the `is_shutting_down` gate before it was set can still
        // land its claim *after* the release runs, and the `shutdown_all` above
        // does one DB write per active run in between. The drain is bounded (3
        // passes, stopping on the first empty one) so it stays inside
        // `SHUTDOWN_HOOK_TIMEOUT`, which still wraps this whole task.
        match agentic_runtime::crud::drain_claims_for_worker(&db, worker_id).await {
            Ok(0) => {}
            Ok(released) => tracing::info!(
                target: "recovery",
                released,
                worker_id,
                "graceful shutdown: released claims back to the queue"
            ),
            Err(e) => tracing::warn!(
                target: "recovery",
                error = %e,
                worker_id,
                "graceful shutdown: failed to release claims; the reaper will \
                 reclaim them after the visibility timeout"
            ),
        }
    });
    // A poisoned lock only means some other thread panicked while holding a
    // `Vec<JoinHandle>`; the Vec is still structurally sound, so recover
    // rather than turn a shutdown-path detail into a panic.
    SHUTDOWN_HOOKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(handle);
}

/// Register a task the serve command should wait for (bounded) before the
/// process exits — work that must happen once the shutdown token is cancelled,
/// like the final token-usage flush.
pub fn register_shutdown_hook(handle: tokio::task::JoinHandle<()>) {
    SHUTDOWN_HOOKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(handle);
}

/// Wait for every registered shutdown hook to finish, bounded by
/// [`SHUTDOWN_HOOK_TIMEOUT`].
///
/// The hooks are detached tasks racing process exit; without this the claim
/// release in `shutdown_all` is a coin flip. Bounded because a slow database
/// must not hold the pod past its termination grace period — on timeout we
/// degrade to the pre-existing behaviour, where the reaper reclaims the
/// claims once the visibility timeout expires.
///
/// `shutdown_token` is the one the hooks are parked on. If it was never
/// cancelled the server is unwinding from an error rather than a signal, so
/// the hooks will never fire and waiting on them would just burn the full
/// timeout and log a shutdown warning for a failure that isn't one.
pub async fn await_shutdown_hooks(shutdown_token: &tokio_util::sync::CancellationToken) {
    if !shutdown_token.is_cancelled() {
        return;
    }

    let handles: Vec<_> =
        std::mem::take(&mut *SHUTDOWN_HOOKS.lock().unwrap_or_else(|e| e.into_inner()));
    if handles.is_empty() {
        return;
    }

    let drain = async {
        for handle in handles {
            // A hook that panicked has already logged; the remaining hooks
            // still deserve their chance to release.
            let _ = handle.await;
        }
    };

    if tokio::time::timeout(SHUTDOWN_HOOK_TIMEOUT, drain)
        .await
        .is_err()
    {
        tracing::warn!(
            target: "recovery",
            timeout_secs = SHUTDOWN_HOOK_TIMEOUT.as_secs(),
            "graceful shutdown: claim release timed out; the reaper will reclaim"
        );
    }
}

/// The in-process global driver loop: after one-shot startup recovery, re-run
/// recovery on an interval so scheduler-seeded (Phase 2) and crash-orphaned
/// `scope_owned = false` runs are driven to completion without a per-request
/// coordinator. It also fires the periodic schedule + monitor-scan ticks
/// (`tick_schedules` / `tick_monitor_schedules`).
///
/// Enabled by ROLE, not a standalone flag: every role except the stateless
/// `serve` replica runs it (`all` / `ide` / `worker`). `OXY_INPROC_GLOBAL_WORKER`
/// remains an override in both directions (`=0` forces it off on a non-serve
/// node). Firing is exactly-once across replicas via the scheduler `next_run_at`
/// CAS, so several eligible nodes running it concurrently is safe — no leader
/// election needed.
pub const INPROC_GLOBAL_WORKER_ENV: &str = "OXY_INPROC_GLOBAL_WORKER";
const INPROC_GLOBAL_WORKER_INTERVAL_ENV: &str = "OXY_INPROC_GLOBAL_WORKER_INTERVAL_SECS";
// `oxy-workspace-runtime`'s `driver_ctx` since decompose R0 (2026-11-23).
use oxy_shared::fleet_role::DEFAULT_INPROC_GLOBAL_WORKER_INTERVAL_SECS;

pub fn inproc_global_worker_enabled() -> bool {
    // Explicit env override wins, in both directions.
    if let Ok(v) = std::env::var(INPROC_GLOBAL_WORKER_ENV) {
        return matches!(v.as_str(), "1" | "true" | "yes" | "on");
    }
    // Otherwise derive from the process role: only the stateless serve replica
    // skips the periodic driver (it offloads to the worker fleet). Single source
    // of truth so a single `OXY_ROLE=all` instance always drains its own queue.
    oxy_app_core::pods::role_manifest::role_runs_inprocess_workers(
        oxy_app_core::pods::role_manifest::current_process_role(),
    )
}

pub fn inproc_global_worker_interval() -> std::time::Duration {
    let secs = std::env::var(INPROC_GLOBAL_WORKER_INTERVAL_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(DEFAULT_INPROC_GLOBAL_WORKER_INTERVAL_SECS);
    std::time::Duration::from_secs(secs)
}

/// Whether this process may run the **one-shot startup pass** of
/// [`spawn_recovery`] — the `recover_active_runs` sweep that resumes every
/// interrupted run, as opposed to the periodic stranded-run tick.
///
/// The two passes select differently, and only one of them is safe to run from
/// a process that did not host the coordinators:
///
/// - The periodic tick (`find_stuck_runs`) and the latency worker
///   (`find_pending_global_runs`) both carry a **queue predicate**. A run a
///   live coordinator is driving always has a `claimed` — or `queued` +
///   `scope_owned = true` — entry in `agentic_task_queue`, and both queries
///   exclude exactly that. They cannot poach a live run, from any process.
/// - The one-shot pass (`get_resumable_root_runs`) has **no queue predicate**.
///   Its only guard is the driver lease. Every driver takes it now (see below),
///   but a lease taken by a driver that has just died still reads live for up
///   to the TTL, and the pass also resumes `awaiting_input` and `shutdown`
///   roots, which no driver holds by design.
///
/// That is sound in `oxy serve` (role `ide` / `all`), the one process whose
/// own direct drives it is recovering. It is **not** the right pass for
/// `oxy worker`: a worker restart (rolling deploy, OOM, HPA scale-up) says
/// nothing about a run parked on human input or marked `shutdown` by the `ide`
/// — those belong to the process that will host their coordinator. Hence the
/// split.
///
/// **Every live driver now holds the driver lease** — recovery drives always
/// did, and direct drives (chat, builder, custom-app asks on a serve replica,
/// interactive automations and backfills) take it through
/// `agentic_runtime::lifecycle::driver_lease`. So the one-shot pass, which is
/// lease-gated, no longer selects a run a live peer is driving (a serve
/// replica's ask was the case that reached it). What the lease costs is that a
/// driver which died moments before this boot still looks live for up to
/// `DRIVER_LEASE_TTL_SECS`; hence the pass runs a second time after
/// [`LAPSED_LEASE_PASS_DELAY`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupPass {
    /// Run it — this process is the one whose death orphaned the runs
    /// (`oxy serve`, whose own direct-drives went down with it).
    Run,
    /// Skip it and go straight to the queue-gated loops (`oxy worker`, which
    /// hosts no coordinators of its own and cannot tell a live peer's run from
    /// an orphan). Costs at most `STRANDED_GRACE_SECS` + one tick of latency:
    /// `find_stuck_runs` selects `needs_resume` / `shutdown` too, and covers
    /// `analytics` roots (chat runs a dead serve replica was driving) as well
    /// as `workflow` / `airway`, so nothing is lost, only delayed. An
    /// `awaiting_input` root is re-driven by its answer, from any replica.
    Skip,
}

/// When the one-shot startup pass runs a second time.
///
/// The previous process's drives held driver leases, heartbeated every third
/// of the TTL; a crash leaves them looking live for up to
/// `DRIVER_LEASE_TTL_SECS`, and the first pass skips them. By this delay every
/// dead driver's lease has lapsed, while a live peer's has been renewed, so the
/// second pass picks up exactly the runs the first one had to leave.
const LAPSED_LEASE_PASS_DELAY: std::time::Duration =
    std::time::Duration::from_secs(agentic_runtime::crud::DRIVER_LEASE_TTL_SECS as u64 + 15);

/// Spawn startup recovery in the background. Returns immediately.
///
/// The spawned task rebuilds a per-workspace `PlatformContext`
/// and hands it to the startup pass (`recover_active_runs`) so runs interrupted by a server
/// restart actually resume instead of sitting in `needs_resume` forever — see
/// [`StartupPass`] for which callers may do that.
///
/// When [`INPROC_GLOBAL_WORKER_ENV`] is set, the task does not stop after the
/// one-shot pass: it re-runs recovery on an interval (tied to the shutdown
/// token) so the queue has a durable consumer for `scope_owned = false` work.
/// Safe to run from several processes at once: every selection funnels through
/// `recover_single_run`'s `try_acquire_driver` CAS, so the loser of a race
/// skips.
///
/// NOTE: an earlier version of this comment called `get_resumable_root_runs`
/// driver-lease-gated while no direct drive took the lease, so a run a peer
/// process was direct-driving was selected anyway. Direct drives hold the
/// lease now (`agentic_runtime::lifecycle::driver_lease`), which is what makes
/// the second, delayed startup pass safe.
pub fn spawn_recovery(
    agentic_state: Arc<AgenticState>,
    mode: ServeMode,
    // The node's Layer-1 preagg cache, from the same `AppState` the HTTP
    // middleware reads. Threaded down to the two background context builders so
    // queued work — scheduled monitor scans, automations, agentic runs — resolves
    // rollups on the tier its request-driven twin does. Default (no cache) simply
    // compiles to warehouse SQL.
    preagg: PreaggCacheCtx,
    // What the loops call at tier 3 (`agentic-pipeline`, the task registry,
    // the run resolver): the composition root's (`oxy-server`'s
    // `drivers::recovery`), in the place the custom-app task kinds it holds
    // were passed.
    host: Arc<dyn DriverHost>,
    startup: StartupPass,
) {
    let db = agentic_state.db.clone();
    let runtime = agentic_state.runtime.clone();
    let router = agentic_state.router.clone();
    let shutdown = agentic_state.shutdown_token.clone();
    // §12 FU4c: long-lived cache so repeated periodic ticks (and the
    // latency worker, below) reuse the per-workspace OxyProjectContext
    // instead of rebuilding WorkspaceManager every cycle.
    let ws_cache = super::workspace_cache::new_workspace_context_cache();

    // Which Global runs THIS process drives. Decided ONCE, here, for the life
    // of the process — role and env are both fixed at boot — and handed to
    // every selection this process makes: the latency worker's probe and gate
    // (every second), the periodic stranded tick (every `interval`) and the
    // one-shot startup pass. What the boot log announces is what all of them
    // apply; there is no second read for them to disagree through. The two
    // passes that reap — the tick and the startup pass — cannot be left out:
    // each re-queues a dead worker's claim and then selects the run it freed,
    // so a gate that skipped either would hand that worker's run to this node.
    let policy = super::drive_policy::drive_policy();

    // §12 FU4c latency worker — shared across local and cloud modes.
    // Drains `queued scope_owned=false` rows at sub-second latency
    // instead of waiting for the periodic loop's grace window.
    //
    // The cloud-mode branch (added when `agentic_runs.workspace_id`
    // landed) groups pending rows by workspace and routes each to the
    // right cached `PlatformContext` via `ws_cache`; no need for one
    // worker per workspace.
    if inproc_global_worker_enabled() {
        super::drive_policy::announce(policy);
        host.announce_reconcile();
        spawn_airhouse_tenant_sweeper(db.clone(), shutdown.clone());
        super::run_retention::spawn(db.clone(), shutdown.clone());
        spawn_latency_worker(
            db.clone(),
            runtime.clone(),
            router.clone(),
            mode,
            shutdown.clone(),
            ws_cache.clone(),
            preagg.clone(),
            host.clone(),
            policy,
        );
    } else if matches!(mode, ServeMode::Cloud) {
        // Reached only when the global driver was explicitly disabled
        // (`OXY_INPROC_GLOBAL_WORKER=0`) on a non-serve node — the derived
        // default already turns it OFF for `serve` (which offloads to the worker
        // fleet) and ON for every other role. Loud signal because in cloud mode
        // with no node draining the queue, `TaskSpec::Compile` tasks (which the
        // compile boundary depends on) never run, so workspaces stay uncompiled
        // and unservable by the stateless fleet. Compile execution needs the
        // workspace working copy on disk, so the node running the driver must
        // have it. See internal-docs/compile-boundary.md.
        tracing::warn!(
            target: "recovery",
            "in-process global driver is explicitly OFF on a cloud node — queued \
             Global tasks (compiles in particular) will NOT be drained here. Ensure \
             a node with the workspace working copy runs the global driver (it is on \
             by default for every role except serve), or compiles never run. See \
             internal-docs/compile-boundary.md."
        );
    }

    tokio::spawn(async move {
        match startup {
            StartupPass::Run => {
                let recovered = run_recovery(
                    &db,
                    runtime.clone(),
                    router.clone(),
                    mode,
                    false, // one-shot startup recovery: every coordinator is dead
                    ws_cache.clone(),
                    preagg.clone(),
                    host.clone(),
                    policy,
                )
                .await;
                if recovered > 0 {
                    tracing::info!(
                        target: "recovery",
                        recovered,
                        mode = mode.label(),
                        "startup recovery resumed interrupted runs"
                    );
                }
                // Once more after the lease TTL — see `LAPSED_LEASE_PASS_DELAY`.
                let (db, runtime, ws_cache, preagg, shutdown, host) = (
                    db.clone(),
                    runtime.clone(),
                    ws_cache.clone(),
                    preagg.clone(),
                    shutdown.clone(),
                    host.clone(),
                );
                let router = router.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = shutdown.cancelled() => return,
                        _ = tokio::time::sleep(LAPSED_LEASE_PASS_DELAY) => {}
                    }
                    let recovered = run_recovery(
                        &db, runtime, router, mode, false, ws_cache, preagg, host, policy,
                    )
                    .await;
                    if recovered > 0 {
                        tracing::info!(
                            target: "recovery",
                            recovered,
                            mode = mode.label(),
                            "startup recovery resumed runs whose previous driver's lease lapsed"
                        );
                    }
                });
            }
            StartupPass::Skip => tracing::info!(
                target: "recovery",
                mode = mode.label(),
                "skipping the one-shot startup pass: this process hosts no \
                 coordinators, so a resumable-looking run may belong to a live \
                 peer. Stranded work is picked up by the queue-gated loops \
                 below instead"
            ),
        }

        if !inproc_global_worker_enabled() {
            return;
        }
        let interval = inproc_global_worker_interval();
        tracing::info!(
            target: "recovery",
            interval_secs = interval.as_secs(),
            mode = mode.label(),
            "in-process global driver loop enabled (OXY_INPROC_GLOBAL_WORKER)"
        );
        // The preview step's run ports, built once for the loop's life.
        let preview_runs = host.preview_runs();
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => {
                    tracing::info!(target: "recovery", "global driver loop: shutdown");
                    break;
                }
                _ = tokio::time::sleep(interval) => {
                    // Every eligible node drives this tick — no leader election
                    // needed. The work it fans out is already exactly-once across
                    // replicas: `tick_schedules` / `tick_monitor_schedules`
                    // CAS-advance `next_run_at` (only the replica whose UPDATE
                    // hits one row fires — see agentic-pipeline::scheduler), and
                    // stranded-run recovery is driver-lease-gated (F1). So N
                    // concurrent drivers self-dedupe, which is strictly better
                    // HA than a single leader: instant failover, no lease, no
                    // SPOF. The only cost is a little redundant polling, which is
                    // a cheap indexed query.
                    let n = run_recovery(
                        &db,
                        runtime.clone(),
                        router.clone(),
                        mode,
                        true, // periodic tick: stranded runs only (never poach a live interactive run)
                        ws_cache.clone(),
                        preagg.clone(),
                        host.clone(),
                        policy,
                    )
                    .await;
                    if n > 0 {
                        tracing::info!(
                            target: "recovery",
                            picked_up = n,
                            "global driver loop: drove scope_owned=false runs"
                        );
                    }
                    // Held workspace-preview runs, and the custom-app runs they ran.
                    super::preview_tick::run(&db, &preview_runs).await;
                    // Token hygiene (spent OIDC jtis, long-expired `ci`
                    // tokens, expiry notices, unused tokens) is
                    // `oxy-api-identity`'s tick, run with the other surfaces'
                    // through `SurfaceSeams::global_ticks`.
                    // The surfaces' every-loop ticks (`GlobalTickSeam`s at
                    // `TickPass::EveryLoop`), last, on every pass of this loop
                    // whatever this node claimed: today the weekly custom-app
                    // usage report (`oxy-api-billing`), written once a week and
                    // emailed to the staff who want it. Claimed by a unique row
                    // per week and per address, throttled per process, so every
                    // driver running it writes and sends once between them.
                    oxy_app_core::seams::run_loop_ticks(&db, chrono::Utc::now()).await;
                }
            }
        }
    });
}

/// Pure async recovery entry point — separated from [`spawn_recovery`] so
/// tests can drive it without a background task.
pub(super) async fn run_recovery(
    db: &DatabaseConnection,
    runtime: Arc<RuntimeState>,
    router: Arc<dyn agentic_runtime::router::TaskRouter>,
    mode: ServeMode,
    // `true` = periodic global-driver tick (drive stranded runs only);
    // `false` = one-shot startup recovery (drive all resumable runs).
    periodic: bool,
    ws_cache: Arc<super::workspace_cache::WorkspaceContextCache>,
    preagg: PreaggCacheCtx,
    host: Arc<dyn DriverHost>,
    // Applied by both passes: the periodic tick's `recover_stranded_runs`
    // gates everything it selects; the one-shot startup pass gates only the
    // roots another node's latency worker can see (see
    // `recover_active_runs`).
    policy: DrivePolicy,
) -> usize {
    match mode {
        ServeMode::Local => {
            recover_local(
                db, runtime, router, periodic, ws_cache, preagg, host, policy,
            )
            .await
        }
        // The periodic tick claims a bounded batch of workspaces instead of
        // visiting every one on every node — see `oxy-server`'s
        // `drivers::periodic`.
        ServeMode::Cloud if periodic => {
            host.periodic_tick(PeriodicTick {
                db: db.clone(),
                runtime,
                router,
                ws_cache,
                preagg,
                policy,
            })
            .await
        }
        ServeMode::Cloud => {
            recover_all_workspaces(db, runtime, router, ws_cache, preagg, host, policy).await
        }
    }
}

async fn recover_local(
    db: &DatabaseConnection,
    runtime: Arc<RuntimeState>,
    router: Arc<dyn agentic_runtime::router::TaskRouter>,
    periodic: bool,
    ws_cache: Arc<super::workspace_cache::WorkspaceContextCache>,
    preagg: PreaggCacheCtx,
    host: Arc<dyn DriverHost>,
    policy: DrivePolicy,
) -> usize {
    let cwd = match std::env::current_dir() {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(target: "recovery", error = %e, "local recovery: no cwd, skipping");
            return 0;
        }
    };

    let Some(project_ctx) = ws_cache
        .get_or_build(LOCAL_WORKSPACE_ID, || async {
            build_local_project_ctx(&cwd, db, &preagg.parts(), &host.runtime_host()).await
        })
        .await
    else {
        return 0;
    };
    // The run platform, the monitor scan's platform and the Phase 2 scheduler
    // tick's workspace surface (airway seeds need one) are all this context;
    // the host takes it as each of them.

    if periodic {
        // Local-mode workspace_id == LOCAL_WORKSPACE_ID (Uuid::nil()).
        // Stamped on every local run by the `start_*_run` paths; we
        // filter the selection by it so the SELECT can't drift across
        // workspaces if a cloud DB is ever pointed at a local server.
        let recovered = host
            .drive_stranded_runs(RecoverArgs {
                db,
                runtime,
                ctx: project_ctx.clone(),
                router,
                workspace_id: Some(LOCAL_WORKSPACE_ID),
                preagg: &preagg,
                policy,
            })
            .await;
        // Periodic tick drives the cron scheduler, scoped to this
        // workspace (§12 FU4b). Local mode = the single LOCAL_WORKSPACE_ID.
        let fired = host
            .tick_schedules(db, LOCAL_WORKSPACE_ID, &project_ctx)
            .await;
        if fired > 0 {
            tracing::info!(target: "scheduler", fired, workspace_id = %LOCAL_WORKSPACE_ID, "periodic tick fired schedules");
        }
        host.bootstrap_monitors_from_file(db, LOCAL_WORKSPACE_ID, &cwd)
            .await;
        let monitor_fired = host
            .tick_monitor_schedules(db, LOCAL_WORKSPACE_ID, project_ctx.clone())
            .await;
        if monitor_fired > 0 {
            tracing::info!(
                target: "metric_monitoring",
                fired = monitor_fired,
                workspace_id = %LOCAL_WORKSPACE_ID,
                "monitor tick enqueued scans"
            );
        }
        // Fire due per-workspace health rows. Cheap indexed SELECT of due rows
        // only; reconciliation of the rows themselves is NOT done here (see the
        // startup branch below).
        let health_fired = host.tick_health_schedules(db).await;
        if health_fired > 0 {
            tracing::info!(target: "health_eval", "health schedule fired");
        }
        let preagg_fired = host.tick_preagg_schedules(db).await;
        if preagg_fired > 0 {
            tracing::info!(target: "preagg", "preagg schedule fired");
        }
        // The surfaces' global ticks (`SurfaceSeams::global_ticks`; the experiment
        // tick, which advances due runs). Each is exactly-once across replicas by
        // its own CAS, like the schedule ticks above.
        oxy_app_core::seams::run_global_ticks(db, chrono::Utc::now()).await;
        recovered + fired
    } else {
        // Local mode: the single workspace has no `workspaces` row, so skip the
        // orphan prune (an empty table there is not evidence of orphans).
        host.startup_housekeeping(db, false).await;
        host.resume_active_runs(RecoverArgs {
            db,
            runtime,
            ctx: project_ctx,
            router,
            workspace_id: Some(LOCAL_WORKSPACE_ID),
            preagg: &preagg,
            policy,
        })
        .await
    }
}

/// The one-shot startup pass over every workspace: resume each one's
/// interrupted runs. The periodic tick is `oxy-server`'s `drivers::periodic::
/// tick` ([`DriverHost::periodic_tick`]), which claims a bounded batch instead
/// of visiting every workspace.
async fn recover_all_workspaces(
    db: &DatabaseConnection,
    runtime: Arc<RuntimeState>,
    router: Arc<dyn agentic_runtime::router::TaskRouter>,
    ws_cache: Arc<super::workspace_cache::WorkspaceContextCache>,
    preagg: PreaggCacheCtx,
    host: Arc<dyn DriverHost>,
    policy: DrivePolicy,
) -> usize {
    let workspaces = match entity::workspaces::Entity::find().all(db).await {
        Ok(ws) => ws,
        Err(e) => {
            tracing::error!(target: "recovery", error = %e, "cloud recovery: failed to list workspaces");
            return 0;
        }
    };

    if workspaces.is_empty() {
        tracing::info!(target: "recovery", "cloud recovery: no workspaces registered");
        return 0;
    }

    let mut total = 0usize;
    for ws in &workspaces {
        let Some(ref path) = ws.path else {
            continue;
        };

        let runtime_host = host.runtime_host();
        let env = oxy_workspace_runtime::driver_ctx::DriverEnv {
            db,
            preagg: &preagg.parts(),
            host: &runtime_host,
        };
        let Some(project_ctx) =
            worker_ctx::worker_project_ctx(&ws_cache, ws.id, path, ws.current_revision_id, env)
                .await
        else {
            // build_cloud_project_ctx_inner already logged the failure cause.
            continue;
        };

        let n = host
            .resume_active_runs(RecoverArgs {
                db,
                runtime: runtime.clone(),
                ctx: project_ctx,
                router: router.clone(),
                workspace_id: Some(ws.id),
                preagg: &preagg,
                policy,
            })
            .await;

        if n > 0 {
            tracing::info!(
                target: "recovery",
                workspace_id = %ws.id,
                recovered = n,
                "cloud recovery: resumed runs for workspace"
            );
        }
        total += n;
    }
    // Legacy-row and orphan cleanup, once per boot. The per-workspace cadence
    // backfill that used to run here is claim-gated in the periodic tick
    // (`oxy-server`'s `drivers::periodic::reconcile`): a workspace is
    // reconciled when its revision changed or its hourly net comes round, not
    // here on every node.
    host.startup_housekeeping(db, true).await;
    total
}

/// Remove the Airhouse tenants that workspace deletes recorded, every
/// [`airhouse::workspace_delete::SWEEP_INTERVAL`]. On the nodes that drive the
/// queue (every role but serve); several sweep at once and each claims its own
/// rows. Not a queued run: the run driver retires every run whose workspace is
/// gone, which is all of these — see `airhouse::workspace_delete`.
fn spawn_airhouse_tenant_sweeper(
    db: sea_orm::DatabaseConnection,
    shutdown: tokio_util::sync::CancellationToken,
) {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => break,
                _ = tokio::time::sleep(airhouse::workspace_delete::SWEEP_INTERVAL) => {
                    airhouse::workspace_delete::sweep(&db).await;
                }
            }
        }
    });
}

// ── Per-workspace context builders (used by the cache, §12 FU4c) ───────────

/// §12 FU4c latency-worker spawn (local + cloud).
///
/// Polls `find_pending_global_runs` every ~1s and drives any
/// freshly-seeded `queued scope_owned = false` runs immediately, instead
/// of waiting for the periodic loop's grace window (≈ grace + interval).
/// Concurrency-safe vs. the periodic loop: both call `recover_single_run`
/// which CAS-acquires the driver lease, so the loser of any race skips.
///
/// **Local mode:** rebuild/reuse the single `LOCAL_WORKSPACE_ID` context
/// every tick and drive any pending row.
///
/// **Cloud mode:** discover which workspaces actually have pending rows
/// via `find_pending_global_runs(None)`, then drive each workspace's
/// rows with its own cached context. This is a single shared worker, not
/// one-per-workspace — the routing is per-row via `agentic_runs.workspace_id`.
#[allow(clippy::too_many_arguments)]
fn spawn_latency_worker(
    db: sea_orm::DatabaseConnection,
    runtime: Arc<RuntimeState>,
    router: Arc<dyn agentic_runtime::router::TaskRouter>,
    mode: ServeMode,
    shutdown: tokio_util::sync::CancellationToken,
    ws_cache: Arc<super::workspace_cache::WorkspaceContextCache>,
    preagg: PreaggCacheCtx,
    host: Arc<dyn DriverHost>,
    // The process's one `drive_policy()` value, decided and announced by
    // `spawn_recovery`. Every tick is handed it; neither the probe nor the gate
    // re-reads the environment.
    policy: DrivePolicy,
) {
    // Configurable for soak tuning; default 1s.
    let poll = match std::env::var("OXY_LATENCY_WORKER_INTERVAL_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&n| n > 0)
    {
        Some(ms) => std::time::Duration::from_millis(ms),
        None => std::time::Duration::from_millis(1000),
    };
    tracing::info!(
        target: "recovery",
        poll_ms = poll.as_millis() as u64,
        mode = mode.label(),
        "latency worker enabled (OXY_INPROC_GLOBAL_WORKER)"
    );
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => {
                    tracing::info!(target: "recovery", "latency worker: shutdown");
                    break;
                }
                _ = tokio::time::sleep(poll) => {
                    // Race the whole tick against shutdown. A poll (or a run
                    // drive) already in flight when a co-located DB dies on
                    // shutdown would otherwise block the full pool
                    // `ACQUIRE_TIMEOUT` (~30s) before erroring, delaying the
                    // bounded shutdown-hook wait that follows serve. On
                    // shutdown we abandon the tick and break; any half-driven
                    // Global run is picked back up by recovery on restart (or
                    // by a peer), gated by the driver lease.
                    let tick = async {
                        match mode {
                            ServeMode::Local => {
                                tick_local(
                                    &db,
                                    &runtime,
                                    &router,
                                    &ws_cache,
                                    &preagg,
                                    &host,
                                    policy,
                                )
                                .await
                            }
                            ServeMode::Cloud => {
                                tick_cloud(
                                    &db,
                                    &runtime,
                                    &router,
                                    &ws_cache,
                                    &preagg,
                                    &host,
                                    policy,
                                )
                                .await
                            }
                        }
                    };
                    let n = tokio::select! {
                        _ = shutdown.cancelled() => {
                            tracing::info!(target: "recovery", "latency worker: shutdown during poll");
                            break;
                        }
                        n = tick => n,
                    };
                    if n > 0 {
                        tracing::debug!(
                            target: "recovery",
                            picked_up = n,
                            mode = mode.label(),
                            "latency worker: drove pending Global runs"
                        );
                    }
                }
            }
        }
    });
}

/// Local-mode tick: single cached context, no per-row routing needed.
///
/// One span per driver pass, which is what makes the `recovery`, `scheduler`,
/// `metric_monitoring`, `health_eval` and `preagg` lines emitted underneath it
/// correlate: they are the loudest untraced targets on `oxy-worker`, which
/// carried a trace id on **0** of 4,179 log lines
/// (`internal-docs/2026-09-09-hyperdx-observability-findings.md` §3). The span
/// sits on the outer pass rather than on each `tick_*` so a workspace fleet
/// does not multiply one heartbeat into hundreds of spans — one pass, one
/// trace, every line in it.
#[allow(clippy::too_many_arguments)]
#[tracing::instrument(
    target = "recovery",
    name = "driver_tick",
    skip_all,
    fields(mode = "local")
)]
async fn tick_local(
    db: &sea_orm::DatabaseConnection,
    runtime: &Arc<RuntimeState>,
    router: &Arc<dyn agentic_runtime::router::TaskRouter>,
    ws_cache: &Arc<super::workspace_cache::WorkspaceContextCache>,
    preagg: &PreaggCacheCtx,
    host: &Arc<dyn DriverHost>,
    policy: DrivePolicy,
) -> usize {
    let Ok(cwd) = std::env::current_dir() else {
        return 0;
    };
    let Some(ctx) = ws_cache
        .get_or_build(LOCAL_WORKSPACE_ID, || async {
            build_local_project_ctx(&cwd, db, &preagg.parts(), &host.runtime_host()).await
        })
        .await
    else {
        return 0;
    };
    host.drive_pending_runs(RecoverArgs {
        db,
        runtime: runtime.clone(),
        ctx,
        router: router.clone(),
        workspace_id: Some(LOCAL_WORKSPACE_ID),
        preagg,
        policy,
    })
    .await
}

/// Cloud-mode tick: discover which workspaces have pending rows, then
/// drive each one with its own cached context. We probe the unfiltered
/// SELECT once per tick to avoid scanning every workspace in the DB when
/// most have no work; the per-workspace re-select inside `drive_pending`
/// CAS-protects against double-drive across replicas.
///
/// Spanned for the same reason as [`tick_local`], and it matters more here:
/// cloud is the mode the fleet actually runs, so this is the root every
/// scheduler / recovery / monitor line on `oxy-worker` hangs off.
#[allow(clippy::too_many_arguments)]
#[tracing::instrument(
    target = "recovery",
    name = "driver_tick",
    skip_all,
    fields(mode = "cloud")
)]
async fn tick_cloud(
    db: &sea_orm::DatabaseConnection,
    runtime: &Arc<RuntimeState>,
    router: &Arc<dyn agentic_runtime::router::TaskRouter>,
    ws_cache: &Arc<super::workspace_cache::WorkspaceContextCache>,
    preagg: &PreaggCacheCtx,
    host: &Arc<dyn DriverHost>,
    policy: DrivePolicy,
) -> usize {
    use std::collections::HashSet;
    let pending = match agentic_runtime::crud::find_pending_global_runs(db, None).await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(target: "recovery", error = %e, "latency worker: cloud probe failed");
            return 0;
        }
    };
    if pending.is_empty() {
        return 0;
    }

    // A cheap probe-level skip, NOT the gate.
    //
    // This filters only which workspaces are visited: `drive_pending` re-selects
    // per workspace, and that second selection is what feeds the driver lease.
    // The real gate is the `policy` argument threaded into
    // `recover_pending_global_runs`. An earlier revision had only this
    // partition and believed it sufficient — it is not, because a workspace
    // with a compile AND any other pending Global run still reached the drive.
    //
    // Decline undrivable runs BEFORE the lease, not after the claim.
    //
    // A claim has no `task_kind` predicate, so any eligible driver wins
    // any row — but a node may be unable (compile without a working copy) or
    // unwanted (heavy work on the ide, see `drive_policy_for`) as its driver.
    // Failing after the claim makes success a coin flip on poll phase;
    // deferring after the claim is worse still, because only the lease-holder
    // may claim the row, so the deferring process re-selects its own work
    // every few seconds while its heartbeat excludes every other node from
    // `find_pending_global_runs` entirely — ending in a dead-lettered queue
    // row and a run stuck non-terminal.
    //
    // Skipping at selection leaves the run untouched, `driver_id IS NULL`, and
    // therefore selectable by the next eligible tick. That is the handoff the
    // other approaches only claimed.
    //
    // Same policy as the gate, and the same VALUE: `policy` is this tick's
    // argument, passed on to `drive_pending`, and split here by the same
    // `partition_drivable` the gate uses. A probe that skips MORE than the
    // gate silently hides drivable work, so neither consults the policy for
    // itself.
    // Kept whole for `retire_orphaned_runs` below. Retiring a run whose
    // workspace row is gone is a plain DB write that needs no workspace
    // context, so it is NOT a capability this node can lack — filtering it by
    // the driving exclusion would let an orphan of a declined kind sit
    // un-retired, which is the shape that pinned the pool on 2026-09-01.
    // Cheap: a clone of a handful of small structs, only on ticks that found
    // pending work at all.
    //
    // **Scope: the workspaces this node visits.** `workspaces` below is built
    // from the POST-partition list, so a deleted workspace whose only pending
    // runs are of a declined kind is never visited and `all_pending` is never
    // consulted for it. On a split fleet the other role covers that case — a
    // worker retires orphaned airway, an ide retires orphaned compile — so it
    // is not a stranding. Building `workspaces` from `all_pending` instead
    // would close it, at the cost of a per-tick workspace lookup (every 300 ms)
    // for workspaces this node has already decided it will not drive; that
    // trade is not obviously worth it, and this comment exists so the next
    // reader can make it deliberately rather than discover the gap.
    let all_pending = pending.clone();
    let (pending, declined) = agentic_runtime::drive_policy::partition_drivable(pending, policy);
    if !declined.is_empty() {
        tracing::debug!(
            target: "recovery",
            count = declined.len(),
            role = oxy_app_core::pods::role_manifest::current_process_role().as_str(),
            policy = ?policy,
            "latency worker: leaving runs this node declines for one that takes them"
        );
    }
    if pending.is_empty() {
        return 0;
    }
    let workspaces: HashSet<uuid::Uuid> = pending.iter().map(|r| r.workspace_id).collect();

    let mut total = 0usize;
    for ws_id in workspaces {
        // Resolve workspace path from the workspaces table — cached
        // contexts are keyed by workspace_id, but the FIRST build per id
        // needs the path. Cheap one-row lookup; skipped on cache hits.
        //
        // The row also gives the promoted revision, which tags the cached
        // context: a promote since it was built rebuilds it (see
        // `worker_ctx::worker_project_ctx`).
        let (path, promoted) = match entity::workspaces::Entity::find_by_id(ws_id).one(db).await {
            Ok(found) => {
                let promoted = found.as_ref().and_then(|ws| ws.current_revision_id);
                match classify_workspace(found.map(|ws| ws.path)) {
                    WorkspaceOutcome::Drive(p) => (p, promoted),
                    WorkspaceOutcome::Retire(reason) => {
                        // `all_pending`, not `pending`. Once this workspace is known
                        // unrunnable, every run pointing at it is unrunnable
                        // regardless of whether THIS node would have driven it.
                        // Passing the filtered list leaves a declined kind — a
                        // compile on a worker, an airway run on a deferring ide —
                        // orphaned and re-selected forever.
                        //
                        // Merge note: this argument was written for the
                        // workspace-row-missing case and applies MORE broadly since
                        // #3062, which retires path-less workspaces through this same
                        // arm. Neither branch had both halves.
                        retire_orphaned_runs(db, ws_id, &all_pending, reason, &runtime.observers)
                            .await;
                        continue;
                    }
                }
            }
            // A lookup FAILURE is the one case that must still skip. It says
            // the database was briefly unreachable, not that the workspace is
            // gone — retiring on it would destroy live runs during a blip.
            Err(e) => {
                tracing::warn!(target: "recovery", error = %e, "latency worker: workspace lookup failed");
                continue;
            }
        };

        let runtime_host = host.runtime_host();
        let env = oxy_workspace_runtime::driver_ctx::DriverEnv {
            db,
            preagg: &preagg.parts(),
            host: &runtime_host,
        };
        let Some(ctx) = worker_ctx::worker_project_ctx(ws_cache, ws_id, &path, promoted, env).await
        else {
            // Nothing is compiled for this workspace and this node cannot
            // compile a working copy, so no context to run its work under. A
            // commit compile is the one thing that needs none, and it is how a
            // workspace gets its first revision without the Factory.
            if has_commit_compile(&pending, ws_id)
                && let Some(ctx) =
                    build_commit_compile_ctx(ws_id, &path, db, &preagg.parts(), &runtime_host).await
            {
                total += host
                    .drive_pending_runs(RecoverArgs {
                        db,
                        runtime: runtime.clone(),
                        ctx,
                        router: router.clone(),
                        workspace_id: Some(ws_id),
                        preagg,
                        policy: COMMIT_COMPILES_ONLY,
                    })
                    .await;
            }
            continue;
        };
        total += host
            .drive_pending_runs(RecoverArgs {
                db,
                runtime: runtime.clone(),
                ctx,
                router: router.clone(),
                workspace_id: Some(ws_id),
                preagg,
                policy,
            })
            .await;
    }
    total
}

/// The only kind driven for a workspace with nothing compiled.
const COMMIT_COMPILES_ONLY: DrivePolicy =
    DrivePolicy::Exactly(&[agentic_runtime::coordinator::COMPILE_GIT_SOURCE_TYPE]);

/// Whether `workspace_id` has a pending commit compile this node may drive.
/// `pending` is already filtered by the node's own policy.
fn has_commit_compile(
    pending: &[agentic_runtime::crud::StuckRun],
    workspace_id: uuid::Uuid,
) -> bool {
    pending.iter().any(|r| {
        r.workspace_id == workspace_id
            && r.source_type.as_deref()
                == Some(agentic_runtime::coordinator::COMPILE_GIT_SOURCE_TYPE)
    })
}

/// What the latency worker should do with a workspace it has just looked up.
///
/// Extracted from [`tick_cloud`]'s match so the decision can be tested without
/// a database. The property worth protecting is not any single arm — it is that
/// **every** non-drivable outcome retires rather than skips, and that is exactly
/// what regressed: the deleted-row arm retired while the path-less arm next to
/// it went on skipping, which is the identical permanent hot loop one door over.
enum WorkspaceOutcome {
    /// The workspace resolves to a path; drive its pending runs.
    Drive(String),
    /// Unrunnable, and no future poll changes that. Retire with this reason.
    Retire(&'static str),
}

/// Classify a `workspaces` lookup that SUCCEEDED.
///
/// `None` — no such row. `Some(None)` — the row exists with no `path`.
/// `Some(Some(p))` — drivable. Deliberately takes the path rather than the
/// model: those two bits are the whole decision, and narrowing the input keeps
/// this callable from a test without constructing an entity.
///
/// A path-less workspace is not the transient state it looks like.
/// `register_project` writes `path` in the same `INSERT` that sets `status`, so
/// a path never "arrives later" — a row without one (local-mode sentinels,
/// demo/listing-only seeded rows) will not grow one, and a pending Global run
/// against it can never be driven.
fn classify_workspace(path: Option<Option<String>>) -> WorkspaceOutcome {
    match path {
        Some(Some(p)) => WorkspaceOutcome::Drive(p),
        Some(None) => WorkspaceOutcome::Retire("workspace has no path"),
        None => WorkspaceOutcome::Retire("workspace no longer exists"),
    }
}

/// Dead-letter every pending Global run on a workspace that cannot be resolved
/// to a path — whether the row is gone or is present without one. See
/// [`classify_workspace`], which decides between those and is the reason both
/// arrive here rather than only the first.
///
/// Such a run is unrunnable **by definition** — the tick needs the workspace
/// path to build a context and there is none, and no future poll will find one.
/// Skipping it therefore does not defer the work, it creates a permanent hot
/// loop: `find_pending_global_runs` re-selects the identical row on the very
/// next poll, on every node running a latency worker.
///
/// That loop took prod down on 2026-09-01. Two orphaned rows kept four
/// processes (`oxy-0` plus three workers) re-selecting at the 300 ms poll
/// interval around the clock; the connections that cost, on top of the other
/// resident loops, pinned `oxy_app` against Postgres' connection ceiling, and
/// the serve fleet — which shares that ceiling — started losing the race and
/// returning 500s after the full 30 s `ACQUIRE_TIMEOUT`. The user-visible
/// symptom was a homepage that intermittently hung for 30 s.
///
/// Terminal is the only correct outcome, so take it here.
async fn retire_orphaned_runs(
    db: &sea_orm::DatabaseConnection,
    ws_id: uuid::Uuid,
    pending: &[agentic_runtime::crud::StuckRun],
    reason: &'static str,
    observers: &agentic_runtime::state::RunObservers,
) {
    for run in pending.iter().filter(|r| r.workspace_id == ws_id) {
        // One transaction for both writes. Cancelling the queue rows is what
        // removes the run from `find_pending_global_runs`, so a terminal write
        // that then failed would strand the run non-terminal AND unselectable —
        // nothing left to retry it. `retire_run` rolls both back instead.
        match agentic_runtime::crud::retire_run(db, &run.run_id, reason, observers).await {
            Ok(()) => tracing::warn!(
                target: "recovery",
                workspace_id = %ws_id,
                run_id = %run.run_id,
                reason,
                "latency worker: retired a pending run whose workspace cannot be resolved"
            ),
            Err(e) => tracing::warn!(
                target: "recovery",
                workspace_id = %ws_id,
                run_id = %run.run_id,
                error = %e,
                "latency worker: failed to retire an orphaned run; rolled back, \
                 retrying next tick"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The regression this file exists to prevent a second time.
    ///
    /// On 2026-09-01 the deleted-workspace arm was taught to retire while the
    /// path-less arm beside it kept skipping. Both are "the tick cannot get a
    /// path, and no later poll will produce one", so both are permanent hot
    /// loops — `find_pending_global_runs` re-selects an untouched row on the
    /// very next tick, forever. Asserting the arms individually would not have
    /// caught it; asserting that NO successful lookup can produce a skip does.
    #[test]
    fn every_unresolvable_workspace_retires_rather_than_skips() {
        for (label, input) in [("row deleted", None), ("row present, no path", Some(None))] {
            assert!(
                matches!(classify_workspace(input), WorkspaceOutcome::Retire(_)),
                "{label}: an unresolvable workspace must retire its runs, not skip                  them — skipping leaves the row selectable and re-polls it forever"
            );
        }
    }

    #[test]
    fn a_workspace_with_a_path_still_drives() {
        match classify_workspace(Some(Some("/workspace/oxy_data/ws".into()))) {
            WorkspaceOutcome::Drive(p) => assert_eq!(p, "/workspace/oxy_data/ws"),
            WorkspaceOutcome::Retire(r) => panic!("a drivable workspace was retired: {r}"),
        }
    }

    /// The two causes stay distinguishable in the retirement reason, which is
    /// what a future reader of `agentic_runs.error_message` has to work from.
    #[test]
    fn retirement_reasons_name_the_actual_cause() {
        let reason = |i| match classify_workspace(i) {
            WorkspaceOutcome::Retire(r) => r,
            WorkspaceOutcome::Drive(_) => panic!("expected a retirement"),
        };
        assert_eq!(reason(None), "workspace no longer exists");
        assert_eq!(reason(Some(None)), "workspace has no path");
    }
}

#[cfg(test)]
mod experiment_tick_wiring_tests {
    fn src() -> &'static str {
        include_str!("recovery.rs")
            .split("\n#[cfg(test)]")
            .next()
            .expect("source splits on its own test-module attribute")
    }

    fn between<'a>(s: &'a str, start: &str, end: &str) -> &'a str {
        s.split(start)
            .nth(1)
            .and_then(|rest| rest.split(end).next())
            .unwrap_or_else(|| panic!("`{start}` … `{end}` not found"))
    }

    /// The every-loop ticks (the weekly usage report, `oxy-api-billing`) run
    /// in the driver's loop itself, after the pass, where the report's
    /// `job::tick` was called inline before it left `oxy-app` — not inside
    /// the pass, whose cloud half ticks only on a node that claimed a
    /// workspace. An ABSENCE again: drop the call and no report is written.
    #[test]
    fn the_driver_loop_runs_the_every_loop_ticks() {
        let s = src();
        let driver_loop = between(
            s,
            "pub fn spawn_recovery(",
            "pub(super) async fn run_recovery(",
        );
        let after_pass = driver_loop
            .split("periodic tick: stranded runs only")
            .nth(1)
            .expect("the loop's periodic `run_recovery` call");
        assert!(
            after_pass.contains("oxy_app_core::seams::run_loop_ticks(&db,"),
            "the global driver's loop must run the every-loop ticks after its pass \
             (the weekly usage report among them)"
        );
        let passes = [
            between(
                s,
                "async fn recover_local(",
                "async fn recover_all_workspaces(",
            ),
            include_str!("../../../server/src/drivers/periodic/mod.rs"),
        ];
        for body in passes {
            assert!(
                !body.contains("run_loop_ticks("),
                "the every-loop ticks run once per loop, not inside a pass"
            );
        }
    }

    /// The regression is an ABSENCE: drop the call and everything compiles,
    /// and no experiment ever advances on that path.
    #[test]
    fn both_global_driver_passes_tick_experiments() {
        let s = src();
        let local = between(
            s,
            "async fn recover_local(",
            "async fn recover_all_workspaces(",
        );
        let cloud = include_str!("../../../server/src/drivers/periodic/mod.rs");
        for (pass, body) in [("local", local), ("cloud", cloud)] {
            assert!(
                body.contains("run_global_ticks("),
                "the {pass} global-driver pass must run the surfaces' global ticks \
                 (the experiment tick among them)"
            );
        }
    }
}
