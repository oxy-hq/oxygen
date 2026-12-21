//! Concurrency groups against Postgres: what a drive pass leases when runs
//! name a group (`agentic_runs.concurrency_key`, `concurrency_max`).
//!
//! The rule under test is the manifest's promise: at most `max` runs of one
//! group leased at once, a run over it left exactly as it was
//! (`driver_id IS NULL`, row `queued`, no recovery budget spent) until a place
//! frees, and nothing outside the group counted against it. The rows are
//! written here by hand, as the writers (the app function seed, the cron fire)
//! will write them.
//!
//! The executor is the lane tests' gate: a run is in flight until the test
//! opens it. Each test uses a lane, a kind and group keys of its own, because
//! this database is shared with every other suite.
//!
//! Run:
//!   cargo nextest run -p agentic-pipeline --test integration -E 'test(concurrency_group_test)'

use std::sync::Arc;

use agentic_pipeline::platform::{IdentityResolver, PlatformContext};
use agentic_pipeline::recovery::DrivePolicy;
use agentic_runtime::state::RuntimeState;
use sea_orm::{ConnectionTrait, DatabaseBackend, FromQueryResult, Statement};
use uuid::Uuid;

use crate::automation_recovery_test::{FakePlatform, test_db};
use crate::lane_limit_test::{Lane, wait_until};

/// A group key no other test uses, in the writers' shape
/// (`<app_id>/<environment>/<group>`).
fn key(environment: &str, group: &str) -> String {
    format!("app-{}/{environment}/{group}", Uuid::new_v4().simple())
}

impl Lane {
    /// A queued run of the lane's kind in group `key` with `max` places.
    async fn seed_in(&self, ws: Uuid, age_secs: i32, key: &str, max: i32) -> String {
        let run_id = self.seed(ws, age_secs).await;
        let scope = key.rsplit_once('/').map_or(key, |(scope, _)| scope);
        self.db
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "UPDATE agentic_runs SET app_scope = $1, concurrency_key = $2, \
                 concurrency_max = $3 WHERE id = $4",
                [scope.into(), key.into(), max.into(), run_id.clone().into()],
            ))
            .await
            .expect("put the run in its group");
        // A group takes its runs oldest `available_at` first, and a task
        // queued `age_secs` ago became claimable then.
        self.delay(&run_id, -age_secs).await;
        run_id
    }

    /// Make the run's queued work claimable `secs` from now: later, as a
    /// delayed task's is, or (negative) since that long ago.
    async fn delay(&self, run_id: &str, secs: i32) {
        self.db
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "UPDATE agentic_task_queue \
                 SET available_at = now() + make_interval(secs => $1) \
                 WHERE root_task_id = $2",
                [secs.into(), run_id.into()],
            ))
            .await
            .expect("delay the run");
    }

    /// A process's startup pass, for one workspace: it resumes every open
    /// root it finds, with no selection snapshot in front of the lease.
    async fn startup_pass(&self, ws: Uuid) {
        let platform: Arc<dyn PlatformContext> = Arc::new(FakePlatform);
        agentic_pipeline::recovery::recover_active_runs(
            self.db.clone(),
            Arc::new(RuntimeState::telling_nobody()),
            platform,
            Arc::new(IdentityResolver),
            agentic_core::task_router::noop_router(),
            Some(ws),
            self.registry.clone(),
            DrivePolicy::ALL,
        )
        .await;
    }

    /// Runs of group `key` a driver holds now.
    async fn leased_in(&self, key: &str) -> i64 {
        #[derive(FromQueryResult)]
        struct Row {
            n: i64,
        }
        Row::find_by_statement(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT count(*)::bigint AS n FROM agentic_runs \
             WHERE concurrency_key = $1 AND driver_id IS NOT NULL",
            [key.into()],
        ))
        .one(&self.db)
        .await
        .unwrap()
        .map_or(0, |r| r.n)
    }

    /// End every run of this test's kind that is still queued, so no later
    /// selection in this shared database finds it.
    async fn retire_queued(&self) {
        for sql in [
            "UPDATE agentic_task_queue SET queue_status = 'cancelled' \
             WHERE root_task_id IN (SELECT id FROM agentic_runs WHERE source_type = $1) \
               AND queue_status = 'queued'",
            "UPDATE agentic_runs SET task_status = 'cancelled', driver_id = NULL, \
                 driver_heartbeat_at = NULL \
             WHERE source_type = $1 AND task_status NOT IN ('done', 'failed', 'cancelled')",
        ] {
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    sql,
                    [self.kind.clone().into()],
                ))
                .await
                .expect("retire the queued runs");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_group_holds_its_next_run_until_a_place_frees() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let lane = Lane::new(&db);
    let group = key("production", "model");
    let ws = Uuid::new_v4();
    let first = lane.seed_in(ws, 60, &group, 1).await;
    let second = lane.seed_in(ws, 30, &group, 1).await;

    lane.pass(ws).await;
    lane.wait_started(&first).await;
    lane.pass(ws).await;
    lane.assert_held(&second).await;
    assert_eq!(lane.leased_in(&group).await, 1);

    // The place frees when the first run ends, and the held run takes it.
    lane.gate.open().await;
    lane.wait_ended(&first).await;
    lane.pass(ws).await;
    lane.wait_started(&second).await;
    lane.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn another_group_another_environment_and_no_group_are_not_counted() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let lane = Lane::new(&db);
    let model = key("production", "model");
    let app = model.split('/').next().unwrap().to_string();
    let ws = Uuid::new_v4();
    let running = lane.seed_in(ws, 90, &model, 1).await;
    lane.pass(ws).await;
    lane.wait_started(&running).await;

    // The same app's other group, the same group in its sandbox, and a run
    // in no group all start while `model` is full.
    let held = lane.seed_in(ws, 80, &model, 1).await;
    let other_group = lane
        .seed_in(ws, 60, &format!("{app}/production/export"), 1)
        .await;
    let sandbox = lane
        .seed_in(ws, 50, &format!("{app}/dev-someone/model"), 1)
        .await;
    let plain = lane.seed(ws, 40).await;
    lane.pass(ws).await;
    for run in [&other_group, &sandbox, &plain] {
        lane.wait_started(run).await;
    }
    lane.assert_held(&held).await;
    lane.finish().await;
    lane.retire_queued().await;
}

/// The group filter runs in the selection's snapshot, before the lane's. In a
/// lane that gives the workspace one more place, a run its full group holds
/// does not take that place from the workspace's younger run in no group.
/// Without the filter the lane admits the older, grouped run, the lease
/// refuses it, and the younger run waits for a later tick.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_group_leaves_the_lanes_place_to_the_workspaces_other_run() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let lane = Lane::new(&db);
    lane.limit(None, Some(2)).await;
    let group = key("production", "model");
    let ws = Uuid::new_v4();
    let running = lane.seed_in(ws, 90, &group, 1).await;
    lane.pass(ws).await;
    lane.wait_started(&running).await;

    let held = lane.seed_in(ws, 60, &group, 1).await;
    let free = lane.seed(ws, 30).await;
    lane.pass(ws).await;
    lane.wait_started(&free).await;
    lane.assert_held(&held).await;
    lane.finish().await;
    lane.retire_queued().await;
}

/// A delayed run is not leased before it is due: leased, it would hold the
/// group's one place for its whole delay.
#[tokio::test(flavor = "multi_thread")]
async fn a_delayed_run_takes_no_place_before_it_is_due() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let lane = Lane::new(&db);
    let group = key("production", "model");
    let ws = Uuid::new_v4();
    let delayed = lane.seed_in(ws, 60, &group, 1).await;
    lane.delay(&delayed, 3_600).await;

    lane.pass(ws).await;
    lane.assert_held(&delayed).await;

    let due = lane.seed_in(ws, 10, &group, 1).await;
    lane.pass(ws).await;
    lane.wait_started(&due).await;
    lane.assert_held(&delayed).await;
    lane.finish().await;
    lane.retire_queued().await;
}

/// The startup pass resumes every open root and filters nothing first, so
/// the lease alone holds the group there: of two queued runs of a one-place
/// group, one is leased. A run that is not due yet is not leased at all.
#[tokio::test(flavor = "multi_thread")]
async fn the_lease_holds_the_group_where_no_selection_filtered_first() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let lane = Lane::new(&db);
    let group = key("production", "model");
    let later = key("production", "later");
    let ws = Uuid::new_v4();
    let older = lane.seed_in(ws, 60, &group, 1).await;
    let younger = lane.seed_in(ws, 30, &group, 1).await;
    let delayed = lane.seed_in(ws, 20, &later, 1).await;
    lane.delay(&delayed, 3_600).await;

    lane.startup_pass(ws).await;
    let gate = lane.gate.clone();
    wait_until("one run of the group to be started", move || {
        gate.started().len() == 1
    })
    .await;
    assert_eq!(lane.leased_in(&group).await, 1, "two runs took one place");
    let waiting = if lane.gate.has_started(&older) {
        younger
    } else {
        older
    };
    lane.assert_held(&waiting).await;
    lane.assert_held(&delayed).await;
    lane.finish().await;
    lane.retire_queued().await;
}

/// The same race as the lanes' `no_two_passes_take_the_last_place`, for a
/// group: one place, eight passes at once, thirty rounds. Each pass is over
/// its own workspace, holding its own run of the group, so every pass's
/// snapshot admits a different run and only the group's lock and count stand
/// between them and the one place.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_two_passes_take_a_groups_last_place() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    for round in 0..30 {
        let lane = Lane::new(&db);
        let group = key("production", "model");
        let mut workspaces = Vec::new();
        for _ in 0..8 {
            let ws = Uuid::new_v4();
            lane.seed_in(ws, 60, &group, 1).await;
            workspaces.push(ws);
        }
        futures::future::join_all(workspaces.iter().map(|ws| lane.pass(*ws))).await;
        let leased = lane.leased_in(&group).await;
        assert!(leased <= 1, "round {round}: {leased} runs took one place");
        lane.finish().await;
        lane.retire_queued().await;
    }
}
