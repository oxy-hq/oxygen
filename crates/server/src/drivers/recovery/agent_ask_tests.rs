//! `drivers::recovery` as the driver of a queued custom-app ask.
//!
//! Every live ask is queued (`oxy-api-custom-apps`'s `agent_ask::start`), so
//! every driver must take the kind and none may decline it for ever. The
//! executor is that crate's; since depth agentic-4 B3 it starts agents through
//! the driver ports, so this root registers it on every driver itself
//! (`drivers::driver_tasks`), which `seam_tests` pins. These pin placement: no
//! role declines a queued ask for ever.

use agentic_pipeline::recovery::{STRANDED_GRACE_SECS, may_drive};

use super::super::drive_policy::{IdeDeferral, Pools, drive_policy_for};
use super::*;
use oxy_surface_core::pods::role_manifest::Role;

/// The `source_type` a queued ask's run carries, and so what the placement
/// gate matches on: the start inserts it as an analytics run. Not
/// `custom_app_agent_ask`, which is only the queue spec's discriminator.
const ASK_SOURCE_TYPE: &str = "analytics";

const EVERY_ROLE: [Role; 4] = [Role::All, Role::Ide, Role::Worker, Role::Serve];
const EVERY_DEFERRAL: [IdeDeferral; 4] = [
    IdeDeferral {
        airway: false,
        queue_work: false,
    },
    IdeDeferral {
        airway: true,
        queue_work: false,
    },
    IdeDeferral {
        airway: false,
        queue_work: true,
    },
    IdeDeferral {
        airway: true,
        queue_work: true,
    },
];

fn drives(role: Role, defer: IdeDeferral, unclaimed_secs: u64) -> bool {
    may_drive(
        Some(ASK_SOURCE_TYPE),
        unclaimed_secs,
        drive_policy_for(role, defer, Pools::SHARED),
    )
}

/// The same for a queued chat run: registered on every driver a release before
/// the `/analytics` start queues one. Its run is an analytics run too, so the
/// placement cases below hold for it unchanged.
#[test]
fn the_driver_registry_executes_queued_chat_runs() {
    let registry = build_custom_task_registry(
        &sea_orm::DatabaseConnection::default(),
        &PreaggCacheCtx::default(),
        &crate::agentic_surface::CustomTasks::new(
            std::sync::Arc::from(Vec::new()),
            &crate::router::test_agentic_state(),
        ),
    );
    let kind = agentic_runtime::queued_run::CHAT_RUN_KIND;
    assert!(
        registry.get(kind).is_some(),
        "`build_custom_task_registry` does not register {kind}"
    );
}

/// No role may decline an ask for ever, under any gate: on a single-process
/// install there is no other node to take it. A deferring `ide` may leave a
/// fresh one for the worker fleet — that is placement — but must take it once
/// nobody has for the grace.
#[test]
fn no_role_declines_a_queued_ask_for_ever() {
    for role in EVERY_ROLE {
        for defer in EVERY_DEFERRAL {
            assert!(
                drives(role, defer, STRANDED_GRACE_SECS),
                "{role:?} with {defer:?} still declines an ask nobody claimed \
                 for the grace: it would never run there"
            );
        }
    }
}

/// Where an ask lands when it is fresh: every role takes it at once, except an
/// `ide` told to leave queue work for the fleet.
#[test]
fn only_an_ide_deferring_queue_work_leaves_a_fresh_ask_for_the_fleet() {
    for role in EVERY_ROLE {
        for defer in EVERY_DEFERRAL {
            let leaves = matches!(role, Role::Ide) && defer.queue_work;
            assert_eq!(drives(role, defer, 0), !leaves, "{role:?} with {defer:?}");
        }
    }
}
