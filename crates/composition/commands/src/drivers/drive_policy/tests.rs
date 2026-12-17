use super::{
    FACTORY_ONLY_KINDS, IDE_DEFER_AIRWAY_ENV, IDE_DEFER_QUEUE_WORK_ENV, IdeDeferral, Pools,
    drive_policy_for,
};
use agentic_core::preview_sample::PREVIEW_AIRWAY_SAMPLE;
use agentic_core::task_kind::{AIRWAY_SOURCE_TYPE, COMPILE_GIT_SOURCE_TYPE, COMPILE_SOURCE_TYPE};
use agentic_runtime::airway::backfill::AIRWAY_BACKFILL_RANGE_KIND;
use agentic_runtime::drive_policy::{DrivePolicy, STRANDED_GRACE_SECS, may_drive};
use oxy_surface_core::pods::role_manifest::Role;

const NEITHER: IdeDeferral = IdeDeferral {
    airway: false,
    queue_work: false,
};
const AIRWAY: IdeDeferral = IdeDeferral {
    airway: true,
    queue_work: false,
};
const QUEUE_WORK: IdeDeferral = IdeDeferral {
    airway: false,
    queue_work: true,
};
const BOTH: IdeDeferral = IdeDeferral {
    airway: true,
    queue_work: true,
};
const EVERY_GATE: [IdeDeferral; 4] = [NEITHER, AIRWAY, QUEUE_WORK, BOTH];
const EVERY_ROLE: [Role; 4] = [Role::Ide, Role::Serve, Role::Worker, Role::All];

/// A spread of what `source_type` can hold: the named kinds, the queued
/// domains, the system kind, host-registered Custom kinds, a kind nobody has
/// written yet, and a row with none.
const KINDS: [Option<&str>; 12] = [
    Some(COMPILE_SOURCE_TYPE),
    Some(COMPILE_GIT_SOURCE_TYPE),
    Some(AIRWAY_SOURCE_TYPE),
    Some(AIRWAY_BACKFILL_RANGE_KIND),
    Some(PREVIEW_AIRWAY_SAMPLE),
    Some("workflow"),
    Some("analytics"),
    Some("preagg_cycle"),
    Some("app_function"),
    Some("health_eval_workspace"),
    Some("a_kind_added_next_year"),
    None,
];

const FRESH: u64 = 0;

/// Every role × every gate combination, written out. A table rather than a
/// loop over a formula, so the expectation cannot inherit a mistake from the
/// function it is checking.
#[test]
fn every_role_and_gate_combination_resolves_to_its_policy() {
    let all = DrivePolicy::ALL;
    let no_compile = DrivePolicy::Except(&[COMPILE_SOURCE_TYPE]);
    let no_airway = DrivePolicy::Defer(&[AIRWAY_SOURCE_TYPE, AIRWAY_BACKFILL_RANGE_KIND]);
    let only_compile = DrivePolicy::Only(&[COMPILE_SOURCE_TYPE]);

    let expected = [
        (Role::Ide, NEITHER, all),
        (Role::Ide, AIRWAY, no_airway),
        (Role::Ide, QUEUE_WORK, only_compile),
        (Role::Ide, BOTH, only_compile),
        (Role::All, NEITHER, all),
        (Role::All, AIRWAY, all),
        (Role::All, QUEUE_WORK, all),
        (Role::All, BOTH, all),
        (Role::Worker, NEITHER, no_compile),
        (Role::Worker, AIRWAY, no_compile),
        (Role::Worker, QUEUE_WORK, no_compile),
        (Role::Worker, BOTH, no_compile),
        (Role::Serve, NEITHER, no_compile),
        (Role::Serve, AIRWAY, no_compile),
        (Role::Serve, QUEUE_WORK, no_compile),
        (Role::Serve, BOTH, no_compile),
    ];
    assert_eq!(expected.len(), EVERY_ROLE.len() * EVERY_GATE.len());
    for (role, defer, want) in expected {
        assert_eq!(
            drive_policy_for(role, defer, Pools::SHARED),
            want,
            "{role:?} with {defer:?}"
        );
    }
}

/// A commit compile against a working-copy compile, for every role under every
/// gate, at the moment it is queued and once it has gone unclaimed for the
/// grace. Written out for the same reason as the table above.
///
/// The two columns that matter are the last four rows of each: a `worker` or
/// `serve` takes `compile_git` at once and never takes `compile`, however long
/// it waits. That is what lets a commit compile leave the Factory while a
/// working-copy compile cannot.
#[test]
fn a_commit_compile_is_drivable_everywhere_and_a_working_copy_compile_is_not() {
    // (role, gate, compile_git fresh, compile_git aged, compile fresh, compile aged)
    let expected = [
        (Role::Ide, NEITHER, true, true, true, true),
        (Role::Ide, AIRWAY, true, true, true, true),
        // A deferring ide leaves the commit compile for the fleet, and takes it
        // only once nobody else has — it keeps the working-copy one throughout.
        (Role::Ide, QUEUE_WORK, false, true, true, true),
        (Role::Ide, BOTH, false, true, true, true),
        (Role::All, NEITHER, true, true, true, true),
        (Role::All, AIRWAY, true, true, true, true),
        (Role::All, QUEUE_WORK, true, true, true, true),
        (Role::All, BOTH, true, true, true, true),
        (Role::Worker, NEITHER, true, true, false, false),
        (Role::Worker, AIRWAY, true, true, false, false),
        (Role::Worker, QUEUE_WORK, true, true, false, false),
        (Role::Worker, BOTH, true, true, false, false),
        (Role::Serve, NEITHER, true, true, false, false),
        (Role::Serve, AIRWAY, true, true, false, false),
        (Role::Serve, QUEUE_WORK, true, true, false, false),
        (Role::Serve, BOTH, true, true, false, false),
    ];
    assert_eq!(expected.len(), EVERY_ROLE.len() * EVERY_GATE.len());
    for (role, defer, git_fresh, git_aged, copy_fresh, copy_aged) in expected {
        let policy = drive_policy_for(role, defer, Pools::SHARED);
        let drives = |kind, unclaimed| may_drive(Some(kind), unclaimed, policy);
        assert_eq!(
            (
                drives(COMPILE_GIT_SOURCE_TYPE, FRESH),
                drives(COMPILE_GIT_SOURCE_TYPE, STRANDED_GRACE_SECS),
                drives(COMPILE_SOURCE_TYPE, FRESH),
                drives(COMPILE_SOURCE_TYPE, STRANDED_GRACE_SECS),
            ),
            (git_fresh, git_aged, copy_fresh, copy_aged),
            "{role:?} with {defer:?}"
        );
    }
}

/// The rollout property: a deployment that sets nothing behaves exactly as it
/// did before either gate existed. Stated as behaviour, not as an enum value —
/// with nothing set an `ide` drives every kind the moment it is queued.
#[test]
fn an_ide_that_sets_nothing_drives_every_kind_at_once() {
    let policy = drive_policy_for(Role::Ide, NEITHER, Pools::SHARED);
    for kind in KINDS {
        assert!(
            may_drive(kind, FRESH, policy),
            "{kind:?} must be driven by an ide with no gate set"
        );
    }
}

/// The new gate: only compile is driven at selection, every other kind —
/// named or not — is left for the fleet.
#[test]
fn an_ide_deferring_queue_work_drives_only_compile_at_selection() {
    let policy = drive_policy_for(Role::Ide, QUEUE_WORK, Pools::SHARED);
    for kind in KINDS {
        let is_compile = kind == Some(COMPILE_SOURCE_TYPE);
        assert_eq!(
            may_drive(kind, FRESH, policy),
            is_compile,
            "{kind:?}: an ide deferring queue work takes compile and nothing else"
        );
    }
}

/// The safety net: whatever the deferring ide left, it takes once nobody else
/// has for the grace — so a missing fleet is slow, never stuck.
#[test]
fn an_ide_deferring_queue_work_takes_every_kind_after_the_grace() {
    let policy = drive_policy_for(Role::Ide, QUEUE_WORK, Pools::SHARED);
    for kind in KINDS {
        assert!(
            may_drive(kind, STRANDED_GRACE_SECS, policy),
            "{kind:?} unclaimed for the grace must fall back to the ide"
        );
    }
}

/// `OXY_IDE_DEFER_AIRWAY` keeps its meaning: airway and only airway is left
/// for the fleet (the runs, and the chunked backfill's outer task that drives
/// them), and an airway run nobody took for the grace is driven by the
/// ide after all — the fallback the periodic tick used to supply on its own,
/// now in the predicate so every loop honours it. The dev environment sets
/// this one, so it must not quietly widen to other kinds.
#[test]
fn the_airway_gate_alone_still_defers_airway_and_nothing_else() {
    let policy = drive_policy_for(Role::Ide, AIRWAY, Pools::SHARED);
    for kind in KINDS {
        let is_airway =
            matches!(kind, Some(k) if k == AIRWAY_SOURCE_TYPE || k == AIRWAY_BACKFILL_RANGE_KIND);
        assert_eq!(may_drive(kind, FRESH, policy), !is_airway, "{kind:?}");
        assert!(
            may_drive(kind, STRANDED_GRACE_SECS, policy),
            "{kind:?}: unclaimed for the grace, the airway gate must let the ide take it"
        );
    }
}

/// Both set: the broader gate wins. If the narrower one won, setting the new
/// flag on the one environment that already had the old one would do nothing.
#[test]
fn the_broader_gate_wins_when_both_are_set() {
    assert_eq!(
        drive_policy_for(Role::Ide, BOTH, Pools::SHARED),
        drive_policy_for(Role::Ide, QUEUE_WORK, Pools::SHARED)
    );
    assert!(!may_drive(
        Some("preagg_cycle"),
        FRESH,
        drive_policy_for(Role::Ide, BOTH, Pools::SHARED)
    ));
}

/// `All` is the single-process deployment: the ide IS the fleet, so deferring
/// would hand the run to nobody and make every job wait out the grace. It must
/// never defer, whichever gate is set — which is why the arms key on
/// `Role::Ide` and not on `process_can_compile()`, true for both.
#[test]
fn a_single_process_deployment_never_defers() {
    for defer in EVERY_GATE {
        let policy = drive_policy_for(Role::All, defer, Pools::SHARED);
        for kind in KINDS {
            assert!(
                may_drive(kind, FRESH, policy),
                "Role::All with {defer:?} left {kind:?} for a fleet that does not exist"
            );
        }
    }
}

/// The pre-existing compile gate survives both ide gates. A worker (and a
/// `serve` whose driver was forced on) owns no working copy, so it declines
/// compile at any age — and must never decline anything else, since it is the
/// node all deferred work is being handed to.
#[test]
fn a_worker_declines_compile_forever_and_takes_everything_else() {
    for role in [Role::Worker, Role::Serve] {
        for defer in EVERY_GATE {
            let policy = drive_policy_for(role, defer, Pools::SHARED);
            for kind in KINDS {
                let is_compile = kind == Some(COMPILE_SOURCE_TYPE);
                for age in [FRESH, STRANDED_GRACE_SECS, 24 * 60 * 60] {
                    assert_eq!(
                        may_drive(kind, age, policy),
                        !is_compile,
                        "{role:?} with {defer:?}: {kind:?} at {age}s"
                    );
                }
            }
        }
    }
}

/// The handoff is complete in both directions. Under every gate combination,
/// each kind has a role that drives it the moment it is queued: what the ide
/// leaves, a worker takes; what a worker cannot run, the ide keeps. A kind
/// neither took would only ever move on the grace fallback.
#[test]
fn no_kind_falls_between_the_ide_and_the_workers() {
    for defer in EVERY_GATE {
        let ide = drive_policy_for(Role::Ide, defer, Pools::SHARED);
        let worker = drive_policy_for(Role::Worker, defer, Pools::SHARED);
        for kind in KINDS {
            assert!(
                may_drive(kind, FRESH, ide) || may_drive(kind, FRESH, worker),
                "{kind:?} with {defer:?}: neither the ide nor a worker drives it at selection"
            );
        }
    }
}

/// Everything the deferring ide keeps is something no worker will take —
/// otherwise the list is a preference dressed as a requirement. And the
/// converse: everything a worker refuses, the deferring ide keeps.
#[test]
fn the_ide_keeps_exactly_what_the_workers_cannot_run() {
    let worker = drive_policy_for(Role::Worker, QUEUE_WORK, Pools::SHARED);
    for kind in FACTORY_ONLY_KINDS {
        assert!(
            !may_drive(Some(kind), FRESH, worker),
            "{kind} is kept on the ide but a worker would drive it too"
        );
    }
    let ide = drive_policy_for(Role::Ide, QUEUE_WORK, Pools::SHARED);
    for kind in KINDS {
        if !may_drive(kind, FRESH, worker) {
            assert!(
                may_drive(kind, FRESH, ide),
                "{kind:?} is refused by workers and left by the deferring ide"
            );
        }
    }
}

fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
    move |name| {
        pairs
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.to_string())
    }
}

/// Both gates default off — the reader over an empty environment.
#[test]
fn both_gates_are_off_when_nothing_is_set() {
    assert_eq!(IdeDeferral::read(env(&[])), NEITHER);
}

/// Each variable switches its own gate and not the other. Spelled as literals
/// on purpose: these names are an operator-facing contract (charts set them),
/// so a rename must fail a test rather than follow the constant.
#[test]
fn each_env_var_switches_only_its_own_gate() {
    assert_eq!(IDE_DEFER_AIRWAY_ENV, "OXY_IDE_DEFER_AIRWAY");
    assert_eq!(IDE_DEFER_QUEUE_WORK_ENV, "OXY_IDE_DEFER_QUEUE_WORK");
    assert_eq!(
        IdeDeferral::read(env(&[("OXY_IDE_DEFER_AIRWAY", "1")])),
        AIRWAY
    );
    assert_eq!(
        IdeDeferral::read(env(&[("OXY_IDE_DEFER_QUEUE_WORK", "1")])),
        QUEUE_WORK
    );
    assert_eq!(
        IdeDeferral::read(env(&[
            ("OXY_IDE_DEFER_AIRWAY", "1"),
            ("OXY_IDE_DEFER_QUEUE_WORK", "1"),
        ])),
        BOTH
    );
}

/// The new gate parses exactly as the old one does: four truthy spellings,
/// everything else off — including an empty value and a different case, so a
/// chart that templates `"false"` or leaves the value blank stays off.
#[test]
fn the_new_gate_parses_like_the_old_one() {
    fn read_one(name: &'static str, value: &'static str) -> IdeDeferral {
        IdeDeferral::read(move |n| (n == name).then(|| value.to_string()))
    }
    for v in ["1", "true", "yes", "on"] {
        assert!(read_one("OXY_IDE_DEFER_QUEUE_WORK", v).queue_work, "{v:?}");
        assert!(read_one("OXY_IDE_DEFER_AIRWAY", v).airway, "{v:?}");
    }
    for v in ["", "0", "false", "no", "off", "TRUE", "2", " 1"] {
        assert!(!read_one("OXY_IDE_DEFER_QUEUE_WORK", v).queue_work, "{v:?}");
        assert!(!read_one("OXY_IDE_DEFER_AIRWAY", v).airway, "{v:?}");
    }
}

/// The real reader, against the ambient environment — pins that neither gate
/// is on unless something set it. Neither variable is set in CI.
#[test]
fn deferral_is_off_unless_an_env_var_is_set() {
    assert_eq!(
        IdeDeferral::from_env(),
        NEITHER,
        "OXY_IDE_DEFER_AIRWAY and OXY_IDE_DEFER_QUEUE_WORK must default off"
    );
}

// ---- The airway pool (`OXY_WORKER_POOL`) and dedicated mode (`OXY_AIRWAY_POOL`) ----

use super::{AIRWAY_KINDS, check_pools, duties_for, is_airway_pool};
use oxy_surface_core::config::worker_pool::{AirwayPool, WorkerPool};

const SHARED: Pools = Pools::SHARED;
const DEDICATED: Pools = Pools {
    worker: WorkerPool::General,
    airway: AirwayPool::Dedicated,
};
const POOL: Pools = Pools {
    worker: WorkerPool::Airway,
    airway: AirwayPool::Shared,
};
const POOL_AND_DEDICATED: Pools = Pools {
    worker: WorkerPool::Airway,
    airway: AirwayPool::Dedicated,
};
const EVERY_POOLS: [Pools; 4] = [SHARED, DEDICATED, POOL, POOL_AND_DEDICATED];

/// Every role × gate × pool setting, written out: 64 rows. `SHARED` repeats
/// the table above, so the new settings provably change nothing when unset.
#[test]
fn every_role_gate_and_pool_combination_resolves_to_its_policy() {
    let all = DrivePolicy::ALL;
    let no_compile = DrivePolicy::Except(&[COMPILE_SOURCE_TYPE]);
    let no_compile_no_airway = DrivePolicy::Except(&[
        COMPILE_SOURCE_TYPE,
        AIRWAY_SOURCE_TYPE,
        AIRWAY_BACKFILL_RANGE_KIND,
        PREVIEW_AIRWAY_SAMPLE,
    ]);
    let defer_airway = DrivePolicy::Defer(&[AIRWAY_SOURCE_TYPE, AIRWAY_BACKFILL_RANGE_KIND]);
    let pool_kinds: &'static [&'static str] = &[
        AIRWAY_SOURCE_TYPE,
        AIRWAY_BACKFILL_RANGE_KIND,
        PREVIEW_AIRWAY_SAMPLE,
    ];
    let never_airway = DrivePolicy::Except(pool_kinds);
    let only_compile = DrivePolicy::Only(&[COMPILE_SOURCE_TYPE]);
    let only_compile_never_airway = DrivePolicy::OnlyExcept {
        only: &[COMPILE_SOURCE_TYPE],
        never: pool_kinds,
    };
    let airway_only = DrivePolicy::Exactly(pool_kinds);
    let nothing = DrivePolicy::Exactly(&[]);

    let mut expected = Vec::new();
    for defer in EVERY_GATE {
        // ide: dedicated wins over the airway gate; the queue-work gate keeps
        // its meaning for every other kind.
        let ide_shared = match (defer.queue_work, defer.airway) {
            (true, _) => only_compile,
            (false, true) => defer_airway,
            (false, false) => all,
        };
        let ide_dedicated = if defer.queue_work {
            only_compile_never_airway
        } else {
            never_airway
        };
        // The pool settings on an ide (and on `all`) are refused at boot; the
        // function still answers, from the airway setting alone.
        expected.extend([
            (Role::Ide, defer, SHARED, ide_shared),
            (Role::Ide, defer, DEDICATED, ide_dedicated),
            (Role::Ide, defer, POOL, ide_shared),
            (Role::Ide, defer, POOL_AND_DEDICATED, ide_dedicated),
            (Role::All, defer, SHARED, all),
            (Role::All, defer, DEDICATED, all),
            (Role::All, defer, POOL, all),
            (Role::All, defer, POOL_AND_DEDICATED, all),
            (Role::Worker, defer, SHARED, no_compile),
            (Role::Worker, defer, DEDICATED, no_compile_no_airway),
            (Role::Worker, defer, POOL, airway_only),
            (Role::Worker, defer, POOL_AND_DEDICATED, nothing),
            (Role::Serve, defer, SHARED, no_compile),
            (Role::Serve, defer, DEDICATED, no_compile_no_airway),
            (Role::Serve, defer, POOL, no_compile),
            (Role::Serve, defer, POOL_AND_DEDICATED, no_compile_no_airway),
        ]);
    }
    assert_eq!(
        expected.len(),
        EVERY_ROLE.len() * EVERY_GATE.len() * EVERY_POOLS.len()
    );
    for (role, defer, pools, want) in expected {
        assert_eq!(
            drive_policy_for(role, defer, pools),
            want,
            "role {role:?}, gates {defer:?}, pools {pools:?}"
        );
    }
}

/// Under dedicated, no ide, general worker or serve node drives an airway
/// kind at any age: no grace hands it over, so a missing pool means the run
/// waits `queued` instead of landing on a node with the wrong credentials.
#[test]
fn a_dedicated_node_never_drives_airway_even_past_the_grace() {
    for role in [Role::Ide, Role::Worker, Role::Serve] {
        for defer in EVERY_GATE {
            let policy = drive_policy_for(role, defer, DEDICATED);
            for kind in AIRWAY_KINDS {
                for age in [FRESH, STRANDED_GRACE_SECS, u64::MAX] {
                    assert!(
                        !may_drive(Some(kind), age, policy),
                        "{role:?} {defer:?} drove {kind} at age {age}"
                    );
                }
            }
        }
    }
}

/// The pool drives the airway kinds at once and nothing else at any age.
#[test]
fn the_airway_pool_drives_airway_and_nothing_else() {
    for defer in EVERY_GATE {
        let policy = drive_policy_for(Role::Worker, defer, POOL);
        for kind in KINDS {
            let airway = kind.is_some_and(|k| AIRWAY_KINDS.contains(&k));
            for age in [FRESH, u64::MAX] {
                assert_eq!(may_drive(kind, age, policy), airway, "{kind:?} at {age}");
            }
        }
    }
}

/// The fleet as rolled out — ide, general workers and serve dedicated, plus
/// the pool — leaves no kind without a node that takes it at selection.
#[test]
fn a_dedicated_fleet_with_its_pool_leaves_no_kind_behind() {
    for defer in EVERY_GATE {
        let nodes = [
            drive_policy_for(Role::Ide, defer, DEDICATED),
            drive_policy_for(Role::Worker, defer, DEDICATED),
            drive_policy_for(Role::Serve, defer, DEDICATED),
            drive_policy_for(Role::Worker, defer, POOL),
        ];
        for kind in KINDS {
            assert!(
                nodes.iter().any(|p| may_drive(kind, u64::MAX, *p)),
                "{kind:?} is driven by no node under {defer:?}"
            );
        }
    }
}

#[test]
fn the_pool_on_anything_but_a_worker_is_refused() {
    for role in [Role::Ide, Role::Serve, Role::All] {
        let err = check_pools(role, POOL).expect_err("pool off a worker must refuse");
        assert!(err.contains("OXY_WORKER_POOL"), "{err}");
    }
}

#[test]
fn the_pool_with_dedicated_in_one_process_is_refused() {
    let err = check_pools(Role::Worker, POOL_AND_DEDICATED).expect_err("drives nothing");
    assert!(err.contains("OXY_AIRWAY_POOL"), "{err}");
}

#[test]
fn dedicated_on_a_single_process_is_refused() {
    let err = check_pools(Role::All, DEDICATED).expect_err("all has no pool beside it");
    assert!(err.contains("OXY_AIRWAY_POOL"), "{err}");
}

#[test]
fn every_combination_that_can_run_boots() {
    for role in EVERY_ROLE {
        assert_eq!(check_pools(role, SHARED), Ok(()), "{role:?}");
    }
    for role in [Role::Ide, Role::Worker, Role::Serve] {
        assert_eq!(check_pools(role, DEDICATED), Ok(()), "{role:?}");
    }
    assert_eq!(check_pools(Role::Worker, POOL), Ok(()));
}

/// What an airway-pool pod turns off: every job outside the airway runs
/// themselves, so it needs neither SES nor S3-wide nor the schedules.
#[test]
fn the_airway_pool_turns_off_everything_but_the_airway_runs() {
    let off = duties_for(Role::Worker, POOL);
    assert!(
        !off.fleet_jobs,
        "storage sweeper, bucket check, usage backfill"
    );
    assert!(!off.airhouse_tenant_sweeper);
    assert!(!off.run_retention);
    assert!(!off.periodic_tick, "schedules, reconcile, monitor scans");
    assert!(!off.loop_ticks, "preview tick, weekly usage email");
    assert!(is_airway_pool(Role::Worker, POOL));
}

#[test]
fn every_other_node_keeps_every_duty() {
    for role in EVERY_ROLE {
        for pools in [SHARED, DEDICATED] {
            let on = duties_for(role, pools);
            assert!(
                on.fleet_jobs
                    && on.airhouse_tenant_sweeper
                    && on.run_retention
                    && on.periodic_tick
                    && on.loop_ticks,
                "{role:?} {pools:?} lost a duty"
            );
            assert!(!is_airway_pool(role, pools));
        }
    }
}
