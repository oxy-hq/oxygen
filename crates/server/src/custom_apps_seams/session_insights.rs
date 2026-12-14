//! The session insights' seams: the tasks a worker runs for them and their
//! fleet jobs, joined to the custom-app lists in [`super::tasks`] and
//! [`super::fleet_jobs`] (`custom_apps_fleet_jobs.rs`). Their own module so the parent stays under its size.

use std::sync::Arc;

use crate::router::{FleetJobSeam, TaskSeam};
use crate::surface_contexts::session_insights::SessionInsightsWorkspacesAdapter;
use oxy_api_custom_apps_serve::insights_ai::{digest_sweep, executor::InsightsAiExecutor, task};
use oxy_api_custom_apps_serve::replay::{forget_executor::ReplayForgetExecutor, forget_task};

use super::fleet::FleetClaimRows;

/// `seams` with the session insights' tasks after them.
pub(super) fn with_tasks(mut seams: Vec<TaskSeam>) -> Vec<TaskSeam> {
    seams.extend(tasks());
    seams
}

/// `seams` with the session insights' fleet jobs after them.
pub(super) fn with_fleet_jobs(mut seams: Vec<FleetJobSeam>) -> Vec<FleetJobSeam> {
    seams.extend(fleet_jobs());
    seams
}

fn tasks() -> [TaskSeam; 2] {
    [
        // Session insights the workspace's own model writes
        // (`insights_ai`): queued by an app admin or the digest sweep.
        TaskSeam {
            kind: task::INSIGHTS_AI_KIND,
            build: |deps| {
                Arc::new(InsightsAiExecutor {
                    db: deps.db.clone(),
                    workspaces: SessionInsightsWorkspacesAdapter::port(
                        crate::runtime_host::runtime_host(),
                    ),
                })
            },
        },
        // A person's recordings deleted again once the index rows still on
        // their way at the delete have landed (`replay::forget_task`).
        TaskSeam {
            kind: forget_task::REPLAY_FORGET_KIND,
            build: |_| Arc::new(ReplayForgetExecutor),
        },
    ]
}

fn fleet_jobs() -> [FleetJobSeam; 2] {
    [
        // Expire session recordings past 30 days, one day's prefix at a time.
        // Claimed per interval: two replicas would only delete the same days.
        FleetJobSeam {
            name: "custom_app_replay_sweeper",
            start: |deps| {
                oxy_custom_apps::storage::replays::spawn_periodic_sweep(
                    (deps.db.clone(), deps.shutdown.clone()),
                    Arc::new(FleetClaimRows),
                )
            },
        },
        // A digest of each app environment's recent sessions, every six
        // hours, and the purge of the rows recording deletes masked. Claimed
        // per interval: it only queues, the digests keyed by the window and the
        // purge as a rewrite ClickHouse runs without a wait.
        FleetJobSeam {
            name: "custom_app_insights_digest_sweep",
            start: |deps| {
                digest_sweep::spawn_periodic_sweep(deps.db.clone(), deps.shutdown.clone())
            },
        },
    ]
}
