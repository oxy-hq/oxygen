//! Which Global-queue runs THIS process drives.
//!
//! One pure decision ([`drive_policy_for`]) over the process role, the two
//! opt-in `ide` gates, read in one place ([`IdeDeferral::from_env`]), and the
//! two pool settings ([`Pools`], `OXY_WORKER_POOL` / `OXY_AIRWAY_POOL`, parsed
//! by `BootConfig`). The combinations that can only strand work are refused at
//! boot by [`check_pools`], and what an airway-pool process starts besides its
//! run selection is [`duties_for`]. The latency
//! worker reads the result once, at spawn, and hands the same value to its
//! probe and to the gate in front of the driver lease on every tick, so the
//! two cannot filter on different rules. The predicate itself is
//! `agentic_pipeline::recovery::may_drive`.

use agentic_core::preview_sample::PREVIEW_AIRWAY_SAMPLE;
use agentic_core::task_kind::{AIRWAY_SOURCE_TYPE, COMPILE_SOURCE_TYPE};
use agentic_runtime::airway::backfill::AIRWAY_BACKFILL_RANGE_KIND;
use agentic_runtime::drive_policy::{DrivePolicy, STRANDED_GRACE_SECS};

use oxy_surface_core::config::BootConfig;
use oxy_surface_core::config::worker_pool::{AirwayPool, WorkerPool};
use oxy_surface_core::pods::role_manifest::{Role, current_process_role};

/// Opt-in: make the `ide` singleton hand **airway** runs to the worker fleet
/// instead of driving them itself. Narrow on purpose — see
/// [`IDE_DEFER_QUEUE_WORK_ENV`] for the general form.
///
/// Default **off**, and that default is the safety property, not laziness. An
/// `ide` + `serve` deployment with no worker replicas has no other driver for
/// a `Global` airway run, so switching this on there costs every pipeline a
/// grace window before the `ide` takes it anyway. Off by default means such a
/// deployment behaves exactly as it does today; an operator who has a worker
/// fleet turns it on and gets the placement they deployed the fleet for.
const IDE_DEFER_AIRWAY_ENV: &str = "OXY_IDE_DEFER_AIRWAY";

/// Opt-in: make the `ide` singleton drive **only** the kinds that need it
/// ([`FACTORY_ONLY_KINDS`]) and leave every other Global run for the worker
/// fleet — automations, pre-aggregation cycles, scheduled custom-app
/// functions, health evals, airway syncs, and any kind added later.
///
/// **A temporary rollout gate.** The intended end state is that an `ide`
/// behaves this way by default; it is a flag only because turning it on moves
/// memory. Everything the Factory stops running lands on the workers, so the
/// fleet has to be sized for it first — a deployment whose workers were sized
/// to carry airway alone will OOM them on the rest. Flip the default, and
/// delete this gate, once worker sizing is settled.
///
/// Default **off**: a deployment that sets nothing behaves exactly as before.
/// Supersedes [`IDE_DEFER_AIRWAY_ENV`] when both are set (airway is one of the
/// kinds it defers).
///
/// Wants a worker fleet but does not hard-require one: a run nobody claims
/// within [`STRANDED_GRACE_SECS`] is driven here after all, so a missing or
/// wedged fleet costs latency, never the run. No effect on any role but `ide`.
const IDE_DEFER_QUEUE_WORK_ENV: &str = "OXY_IDE_DEFER_QUEUE_WORK";

/// The kinds a deferring `ide` keeps: work that cannot run anywhere else.
///
/// - **`compile`** reads the workspace working copy, which is a property of
///   the ROLE (#2822) — every other node declines it, so if the `ide` did too
///   nothing would ever compile.
///
/// **`compile_git` is deliberately not here.** It is a compile that fetches
/// its commit instead of reading a working copy, so it needs no particular
/// node — which is the point of it. Being a different `source_type` is what
/// carries that: a deferring `ide` leaves it for the fleet like any other
/// kind, and a worker, which declines `compile`, takes it.
///
/// Every other kind on the Global queue is one a worker already drives today
/// (a worker declines `compile` and nothing else), so no other *kind* belongs
/// here by construction. A kind that turns out to need the Factory's disk
/// joins this list **and** the workers' exclusion in [`drive_policy_for`] —
/// one without the other either strands it or runs it where it fails.
///
/// **`workflow` is deliberately not here, and it is the one to know about.**
/// No automation needs the Factory as a kind, but one step shape reads the
/// working copy and so behaves differently on a worker: a `sql_file` step the
/// compile boundary does not serve (`modeling/**`, `schemas/**`) fails with
/// "this node holds no workspace files". (`export:` / `cache:` steps and
/// `agent_ref: __builder__` steps were the other two; the compile now refuses
/// both.)
///
/// None of that is new: a worker already drives any automation it wins the
/// race for. What this gate changes is the odds — from "whichever node polled
/// first" to "a worker, always" — so an automation that leans on one of these
/// and has been passing on the runs the `ide` happened to win will stop. Keeping
/// `workflow` here would hide that at the cost of the gate's main purpose
/// (automations are the heavy work), and a source-type gate cannot tell the
/// affected automations from the rest anyway.
const FACTORY_ONLY_KINDS: &[&str] = &[COMPILE_SOURCE_TYPE];

/// The airway kinds: a pipeline run; the chunked backfill's outer task, which
/// drives every chunk in the process that claims it, so it goes where the
/// runs it seeds go; and a workspace preview's Airway sample
/// (`preview_airway_sample`), which runs the same connector code on a preview
/// branch's configuration, the least-trusted input of the three.
///
/// Exactly the `heavy` lane of `internal-docs/airconductor-workloads.md` §6
/// (D2), so `OXY_WORKER_POOL=airway` is `OXY_WORKER_LANES=heavy` and
/// `OXY_AIRWAY_POOL=dedicated` is a lane list without `heavy`.
pub const AIRWAY_KINDS: &[&str] = &[
    AIRWAY_SOURCE_TYPE,
    AIRWAY_BACKFILL_RANGE_KIND,
    PREVIEW_AIRWAY_SAMPLE,
];

/// What `OXY_IDE_DEFER_AIRWAY` defers: the pipeline kinds it always named.
/// Kept apart from [`AIRWAY_KINDS`] so adding the preview sample to the pool
/// does not change what an existing deferral gate does.
const IDE_DEFERRED_AIRWAY: &[&str] = &[AIRWAY_SOURCE_TYPE, AIRWAY_BACKFILL_RANGE_KIND];

/// What a general worker (and a `serve` whose driver was forced on) declines
/// when airway runs have a dedicated pool: the working-copy compile it cannot
/// run, and the airway kinds it must not.
const COMPILE_AND_AIRWAY: &[&str] = &[
    COMPILE_SOURCE_TYPE,
    AIRWAY_SOURCE_TYPE,
    AIRWAY_BACKFILL_RANGE_KIND,
    PREVIEW_AIRWAY_SAMPLE,
];

/// The two pool settings, as this process reads them (`OXY_WORKER_POOL`,
/// `OXY_AIRWAY_POOL`; `oxy_surface_core::config::worker_pool`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pools {
    /// `OXY_WORKER_POOL`: `airway` makes an `oxy worker` the airway pool.
    pub worker: WorkerPool,
    /// `OXY_AIRWAY_POOL`: `dedicated` keeps every other node off airway runs.
    pub airway: AirwayPool,
}

impl Pools {
    /// Neither set: every deployment before the airway pool existed.
    pub const SHARED: Pools = Pools {
        worker: WorkerPool::General,
        airway: AirwayPool::Shared,
    };

    /// This process's settings, from the boot configuration.
    pub fn current() -> Self {
        let config = BootConfig::current();
        Self {
            worker: config.worker_pools.worker_pool,
            airway: config.worker_pools.airway_pool,
        }
    }

    fn dedicated(self) -> bool {
        self.airway == AirwayPool::Dedicated
    }
}

/// Is a process with this role and these settings the airway pool?
pub fn is_airway_pool(role: Role, pools: Pools) -> bool {
    role == Role::Worker && pools.worker == WorkerPool::Airway
}

/// Refuse, at boot, the pool settings that can only strand work or break the
/// isolation the dedicated pool exists for. `Err` names the variables and the
/// fix. Called by `oxy worker` and `oxy serve` once the role is known.
///
/// - **`OXY_WORKER_POOL=airway` on any role but `worker`.** The pool is an
///   `oxy worker` Deployment. An `ide` or `all` limited to airway would never
///   compile, and on `serve` (no driver) the setting would mean nothing while
///   looking like it did something.
/// - **`OXY_WORKER_POOL=airway` with `OXY_AIRWAY_POOL=dedicated`.** The first
///   says "drive only airway", the second "never drive airway": the process
///   would drive nothing. Most likely a chart that set the dedicated flag on
///   every worker Deployment, the pool's included.
/// - **`OXY_AIRWAY_POOL=dedicated` on `OXY_ROLE=all`.** `all` is the single
///   process: it never defers, because nothing else exists to take what it
///   leaves. Ignoring the setting would quietly run pipelines on the node the
///   operator asked to keep them off; honouring it would leave them queued
///   unless an airway pool runs beside it. A deployment that has a pool is a
///   split one, so give this process a fleet role instead.
///
/// Everything else is allowed. In particular an airway pool beside nodes
/// still `shared` is valid: it is the first step of the rollout (deploy the
/// pool, then set `dedicated` on the others), and the pool simply races them.
pub fn check_pools(role: Role, pools: Pools) -> Result<(), String> {
    if pools.worker == WorkerPool::Airway && role != Role::Worker {
        return Err(format!(
            "OXY_WORKER_POOL=airway is for an `oxy worker` (OXY_ROLE=worker), and this \
             process is OXY_ROLE={}. Unset OXY_WORKER_POOL here; the airway pool is its \
             own worker Deployment (internal-docs/worker-fleet.md, \"An airway-only \
             worker pool\").",
            role.as_str()
        ));
    }
    if pools.worker == WorkerPool::Airway && pools.dedicated() {
        return Err(
            "OXY_WORKER_POOL=airway and OXY_AIRWAY_POOL=dedicated are both set: this \
             worker would drive only airway runs and also never drive one, so nothing at \
             all. Set OXY_AIRWAY_POOL=dedicated on every node EXCEPT the airway pool."
                .to_string(),
        );
    }
    if pools.dedicated() && role == Role::All {
        return Err(
            "OXY_AIRWAY_POOL=dedicated on OXY_ROLE=all: the single process drives \
             everything, so it cannot leave airway runs to a pool. Unset it, or run a \
             split fleet (ide/serve/worker) with an airway-pool worker beside it."
                .to_string(),
        );
    }
    Ok(())
}

/// [`check_pools`] over this process's settings, as a boot error. Called by
/// `oxy worker` and `oxy serve` right after the role is resolved.
pub fn refuse_stranding_pools(role: Role) -> Result<(), oxy_shared::errors::OxyError> {
    check_pools(role, Pools::current()).map_err(oxy_shared::errors::OxyError::ConfigurationError)
}

/// What a driving process starts besides its Global-run selection (the
/// latency worker, which every driver runs). Each field is one background
/// job; `true` means this process starts it.
///
/// The airway pool starts none of them. Each is either work for every kind
/// (so not airway's), or needs AWS access its minimal role (the upload bucket
/// and the master key, nothing else) does not have, and every one already
/// runs on the general workers and the `ide`, which keep them unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Duties {
    /// The fleet jobs (`SurfaceSeams::fleet_jobs`): the custom-app storage
    /// sweeper (an S3 LIST per app silo), the usage-backfill sweep, the
    /// asset-bucket lifecycle check (S3 `GetLifecycleConfiguration`) and the
    /// audit chain-head anchor.
    pub fleet_jobs: bool,
    /// The Airhouse tenant sweeper: drops the tenants deleted workspaces left.
    pub airhouse_tenant_sweeper: bool,
    /// Run retention: deletes finished runs past `OXY_RUN_RETENTION_DAYS`.
    pub run_retention: bool,
    /// The claimed periodic tick (`DriverHost::periodic_tick`): per claimed
    /// workspace, stranded runs, cron schedules, the schedule reconcile and
    /// monitor scans, then the global ticks (health evals, pre-aggregation,
    /// experiments, the compile reconcile). When off, the process runs the
    /// stranded-run pass alone instead, for the kinds it drives
    /// (`DriverHost::drive_stranded_runs`): its schedules and the rest are
    /// fired by the nodes whose ticks claim the workspace.
    pub periodic_tick: bool,
    /// The held workspace-preview step and the surfaces' every-loop ticks
    /// (the weekly custom-app usage report, which emails staff through SES).
    pub loop_ticks: bool,
}

/// The [`Duties`] of a process with this role and these settings.
pub fn duties_for(role: Role, pools: Pools) -> Duties {
    let all = !is_airway_pool(role, pools);
    Duties {
        fleet_jobs: all,
        airhouse_tenant_sweeper: all,
        run_retention: all,
        periodic_tick: all,
        loop_ticks: all,
    }
}

/// The two `ide` deferral gates, as set for this process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IdeDeferral {
    /// [`IDE_DEFER_AIRWAY_ENV`].
    pub airway: bool,
    /// [`IDE_DEFER_QUEUE_WORK_ENV`].
    pub queue_work: bool,
}

impl IdeDeferral {
    /// The only reader of either env var.
    fn from_env() -> Self {
        Self::read(|name| std::env::var(name).ok())
    }

    /// [`Self::from_env`] over an injected lookup, so a test can exercise the
    /// names and the parsing without mutating the process environment.
    fn read(var: impl Fn(&str) -> Option<String>) -> Self {
        let on = |name: &str| {
            var(name).is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
        };
        Self {
            airway: on(IDE_DEFER_AIRWAY_ENV),
            queue_work: on(IDE_DEFER_QUEUE_WORK_ENV),
        }
    }
}

/// The policy **this** process applies when it selects Global work.
///
/// Read once, when the latency worker is spawned, and passed down every tick —
/// never re-read between the probe and the gate. They filter at different
/// layers on purpose (see the comment at the probe in `tick_cloud`), but they
/// must filter on the *same rule*: a probe that skips less than the gate
/// merely wastes a workspace visit, while a probe that skips **more** hides
/// work the gate would have driven, and nothing fails — it just silently stops
/// running.
pub fn drive_policy() -> DrivePolicy {
    drive_policy_for(
        current_process_role(),
        IdeDeferral::from_env(),
        Pools::current(),
    )
}

/// The decision behind [`drive_policy`], as a pure function.
///
/// Split out because `PROCESS_ROLE` is a `OnceLock` — a process has exactly one
/// role for its whole life, so a test cannot exercise the other three through
/// the real reader. Same reason `agentic_pipeline::recovery::may_drive` is
/// public: the test drives the predicate production uses instead of a copy that
/// keeps passing after the call site stops applying it.
///
/// Three different reasons to leave a run, and they must not be collapsed:
///
/// - **`compile` on `worker` / `serve`** — a node that *cannot* run it. Absolute
///   ([`DrivePolicy::Except`]): waiting does not produce a working copy. This
///   names the working-copy kind only. A commit compile is `compile_git`
///   (`agentic_core::task_kind::COMPILE_GIT_SOURCE_TYPE`), which every
///   role may drive, so it falls through each arm below as an ordinary kind.
/// - **`airway` on a deferring `ide`** — the one node that *can*, declining as
///   a placement preference. Airway submit routes are `IdeOnly`, so every
///   interactive pipeline is enqueued by the IDE singleton, whose own latency
///   worker polls the same queue at the same interval as the fleet's
///   (`OXY_LATENCY_WORKER_INTERVAL_MS`, default 1 s). Left to race, the pod
///   that just accepted the submit often wins and a memory-heavy pipeline
///   executes in the pod least able to afford it.
///   [`DrivePolicy::Defer`]: the deny-list form of the preference, fallback
///   included.
/// - **everything but `compile` on an `ide` deferring queue work** — the same
///   preference, generalised to an allow-list. [`DrivePolicy::Only`].
///
/// `Role::All` never defers, whatever is set: that is the single-process
/// deployment, where the ide *is* the fleet. Hence the arms key on `Role::Ide`
/// and not on `process_can_compile()`, which is true for both.
///
/// **Neither preference can strand a run**, and both fall back the same way:
/// `may_drive` opens for a deferred kind once it has gone unclaimed for
/// [`STRANDED_GRACE_SECS`], on the `unclaimed_secs` clock both selections
/// report. Every loop that drives Global work applies this one policy — the
/// latency worker's probe and gate, and the periodic stranded tick
/// (`recover_stranded_runs`), which could not stay outside it: that tick is
/// the pass that reaps a dead worker's claim and then selects the freed run,
/// so ungated it handed an OOM-killed airway pipeline to the very node
/// configured not to run it. The one-shot startup pass reaps too, and applies
/// the policy to the roots the latency worker can also see (a `queued` Global
/// row) — never to the rest, which no other loop would pick up. The tick
/// alone was also never a complete net:
/// `find_stuck_runs` selects `workflow` and `airway` **only**, so a declined
/// `preagg_cycle` or `app_function` was invisible to it at any age. Pinned by
/// `an_unclaimed_custom_run_is_invisible_to_the_periodic_tick` and
/// `the_periodic_tick_reads_the_same_clock_as_the_latency_worker` (runtime),
/// `a_deferring_node_takes_unclaimed_work_after_the_grace` and
/// `a_deferring_node_leaves_a_reaped_pipeline_for_the_fleet_first` (pipeline).
///
/// The fleet and the deferring node cannot fight over a normal submit: a
/// worker's latency loop claims within a tick, and both the claim and the
/// driver lease then exclude the run. What is left is exactly the case worth
/// a fallback — *nobody took this for thirty seconds* — so either gate on a
/// deployment whose worker fleet is missing or wedged degrades to slower
/// placement, not a stall.
///
/// **The pools add a fourth reason, and it is absolute.** With
/// `OXY_AIRWAY_POOL=dedicated`, every node but the airway pool declines the
/// airway kinds ([`AIRWAY_KINDS`]) at any age: [`DrivePolicy::Except`], or
/// [`DrivePolicy::OnlyExcept`] for an `ide` deferring queue work. No fallback,
/// on purpose: the pool exists to keep pipelines away from the broad
/// credentials those nodes hold, and a fallback would run one there exactly
/// when the pool is missing. So a missing pool means airway runs wait
/// `queued` (the boot log says so; worker-fleet.md, "An airway-only worker
/// pool", has the query that shows it). **Dedicated wins over both `ide` gates** for the
/// airway kinds, for the same reason; for every other kind the gates keep
/// their meaning. The airway pool itself (`OXY_WORKER_POOL=airway`, `worker`
/// only) drives [`AIRWAY_KINDS`] and never anything else:
/// [`DrivePolicy::Exactly`]. Every other role ignores `OXY_WORKER_POOL`, and
/// `all` ignores `OXY_AIRWAY_POOL`; [`check_pools`] refuses those at boot, so
/// the ignored rows are unreachable in a running process.
pub fn drive_policy_for(role: Role, defer: IdeDeferral, pools: Pools) -> DrivePolicy {
    match role {
        // `Serve` reaches here only if something turned its driver on
        // explicitly (`role_runs_inprocess_workers` is false for it); the
        // compile exclusion is right for it either way, since it owns no
        // working copy.
        Role::Worker | Role::Serve => fleet_policy(role, pools),
        Role::Ide => ide_policy(defer, pools),
        Role::All => DrivePolicy::ALL,
    }
}

/// [`drive_policy_for`] on a `worker` or `serve`.
fn fleet_policy(role: Role, pools: Pools) -> DrivePolicy {
    const COMPILE_ONLY: &[&str] = &[COMPILE_SOURCE_TYPE];
    match (is_airway_pool(role, pools), pools.dedicated()) {
        // The pool and the dedicated flag together drive nothing; refused at
        // boot by `check_pools`, and inert here if it were not.
        (true, true) => DrivePolicy::Exactly(&[]),
        (true, false) => DrivePolicy::Exactly(AIRWAY_KINDS),
        (false, true) => DrivePolicy::Except(COMPILE_AND_AIRWAY),
        (false, false) => DrivePolicy::Except(COMPILE_ONLY),
    }
}

/// [`drive_policy_for`] on an `ide`.
fn ide_policy(defer: IdeDeferral, pools: Pools) -> DrivePolicy {
    match (pools.dedicated(), defer.queue_work, defer.airway) {
        // The isolation wins over the preference for the airway kinds; the
        // queue-work gate keeps its fallback for everything else.
        (true, true, _) => DrivePolicy::OnlyExcept {
            only: FACTORY_ONLY_KINDS,
            never: AIRWAY_KINDS,
        },
        // `OXY_IDE_DEFER_AIRWAY` only deferred what this now never takes.
        (true, false, _) => DrivePolicy::Except(AIRWAY_KINDS),
        // The broader gate wins: airway is among the kinds it defers.
        (false, true, _) => DrivePolicy::Only(FACTORY_ONLY_KINDS),
        (false, false, true) => DrivePolicy::Defer(IDE_DEFERRED_AIRWAY),
        (false, false, false) => DrivePolicy::ALL,
    }
}

/// Say out loud, once at boot, what this node will not drive.
///
/// Every decline is silent by construction otherwise: work simply stops being
/// picked up here, and the only other trace is a per-tick DEBUG line. Both
/// deferral gates have a deployment prerequisite (a worker fleet should
/// exist), so an operator who set one on a fleetless install needs to be able
/// to find this in the boot log.
pub fn announce(policy: DrivePolicy, pools: Pools) {
    let role = current_process_role().as_str();
    match policy {
        DrivePolicy::Except([]) => {}
        DrivePolicy::Except(excluded) => tracing::info!(
            target: "recovery",
            role,
            excluded = ?excluded,
            "this node declines these run kinds at selection; another node must \
             drive them or they stay queued"
        ),
        DrivePolicy::Defer(deferred) => tracing::info!(
            target: "recovery",
            role,
            deferred = ?deferred,
            grace_secs = STRANDED_GRACE_SECS,
            "this node leaves these run kinds for the worker fleet at selection, \
             and drives one here only once it has gone unclaimed for the grace"
        ),
        DrivePolicy::Only(only) => tracing::info!(
            target: "recovery",
            role,
            only = ?only,
            grace_secs = STRANDED_GRACE_SECS,
            "this node drives only these run kinds at selection; every other \
             kind is left for the worker fleet, and driven here only once it \
             has gone unclaimed for the grace"
        ),
        DrivePolicy::OnlyExcept { only, never } => tracing::info!(
            target: "recovery",
            role,
            only = ?only,
            never = ?never,
            grace_secs = STRANDED_GRACE_SECS,
            "this node drives only the `only` run kinds at selection and never the \
             `never` kinds, however long they wait; every other kind is left for \
             the worker fleet, and driven here only once it has gone unclaimed for \
             the grace"
        ),
        DrivePolicy::Exactly(only) => tracing::info!(
            target: "recovery",
            role,
            only = ?only,
            "this node drives only these run kinds, and never any other"
        ),
    }
    announce_pools(role, pools);
}

/// The pool half of [`announce`]: say which pool this is, and, on a node
/// that leaves airway to a dedicated pool, what happens when there is none.
fn announce_pools(role: &str, pools: Pools) {
    if pools.worker == WorkerPool::Airway {
        tracing::info!(
            target: "recovery",
            role,
            worker_pool = "airway",
            "this node is the airway pool (OXY_WORKER_POOL=airway): it drives airway \
             runs and nothing else, and starts no fleet jobs, sweepers, schedule \
             ticks or run retention"
        );
    } else if pools.dedicated() {
        tracing::info!(
            target: "recovery",
            role,
            airway_pool = "dedicated",
            "airway runs belong to a dedicated pool (OXY_AIRWAY_POOL=dedicated): this \
             node never drives one, at any age. With no airway-pool worker running \
             (OXY_WORKER_POOL=airway), they stay queued"
        );
    }
}

#[cfg(test)]
mod tests;
