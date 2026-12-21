//! Lane limits against Postgres: what a drive pass leases when an operator
//! has capped a lane.
//!
//! The rule under test is the one the console promises: at most N runs of a
//! lane in flight across the fleet, at most M per workspace, and a run over
//! the limit is left exactly as it was (`driver_id IS NULL`, row `queued`, no
//! recovery budget spent) until a place frees.
//!
//! A run is "in flight" while its executor has not answered, so the executor
//! here is a gate: it records each start and answers only when the test opens
//! it. Every test uses a lane and a kind of its own, because the limits table
//! is keyed by lane name and this database is shared with every other suite.
//!
//! Run:
//!   cargo nextest run -p agentic-pipeline --test integration -E 'test(lane_limit_test)'

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::lane::{LaneLimit, LaneMap};
use agentic_core::task_executor::{CustomTaskRegistry, TaskExecutor};
use agentic_pipeline::platform::{IdentityResolver, PlatformContext};
use agentic_pipeline::recovery::DrivePolicy;
use agentic_runtime::crud;
use agentic_runtime::state::RuntimeState;
use async_trait::async_trait;
use oxy_airconductor::crud as queue_crud;
use oxy_airconductor::crud::lanes;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, FromQueryResult, Statement};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::automation_recovery_test::{FakePlatform, test_db};

/// Starts every run it is asked to and answers none until [`Gate::open`].
#[derive(Default)]
pub(crate) struct Gate {
    started: Mutex<Vec<String>>,
    waiting: Mutex<Vec<mpsc::Sender<TaskOutcome>>>,
}

impl Gate {
    pub(crate) fn started(&self) -> Vec<String> {
        self.started.lock().unwrap().clone()
    }

    pub(crate) fn has_started(&self, run_id: &str) -> bool {
        self.started.lock().unwrap().iter().any(|r| r == run_id)
    }

    /// Let every run started so far finish.
    pub(crate) async fn open(&self) {
        let waiting: Vec<_> = std::mem::take(&mut *self.waiting.lock().unwrap());
        for outcome in waiting {
            let _ = outcome
                .send(TaskOutcome::Done {
                    answer: "done".into(),
                    metadata: None,
                })
                .await;
        }
    }
}

#[async_trait]
impl TaskExecutor for Gate {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let (_event_tx, events) = mpsc::channel(1);
        let (outcome_tx, outcomes) = mpsc::channel(1);
        self.waiting.lock().unwrap().push(outcome_tx);
        self.started.lock().unwrap().push(assignment.run_id.clone());
        Ok(ExecutingTask {
            events,
            outcomes,
            cancel: CancellationToken::new(),
            answers: None,
        })
    }
}

/// One test's lane: a name and a kind nothing else uses, the gate that runs
/// the kind, and the registry a pass is handed.
pub(crate) struct Lane {
    pub(crate) db: DatabaseConnection,
    name: String,
    pub(crate) kind: String,
    pub(crate) gate: Arc<Gate>,
    pub(crate) registry: Arc<CustomTaskRegistry>,
}

impl Lane {
    pub(crate) fn new(db: &DatabaseConnection) -> Self {
        let tag = Uuid::new_v4().simple().to_string();
        let (name, kind) = (format!("lane_{tag}"), format!("kind_{tag}"));
        let gate = Arc::new(Gate::default());
        let mut registry = CustomTaskRegistry::new();
        registry.register(kind.clone(), gate.clone());
        registry.set_lanes(LaneMap::new(&[(name.as_str(), &[kind.as_str()])]));
        Self {
            db: db.clone(),
            name,
            kind,
            gate,
            registry: Arc::new(registry),
        }
    }

    pub(crate) async fn limit(&self, max: Option<u32>, per_workspace: Option<u32>) {
        let limit = LaneLimit {
            max_in_flight: max,
            max_in_flight_per_workspace: per_workspace,
        };
        lanes::set_lane_limit(&self.db, &self.name, limit, "test", Some("test"))
            .await
            .expect("set the limit");
    }

    /// A root run of the lane's kind with one `queued` Global row, queued
    /// `age_secs` ago.
    pub(crate) async fn seed(&self, ws: Uuid, age_secs: i32) -> String {
        let run_id = format!("{}-{}", self.kind, Uuid::new_v4());
        crud::insert_run(&self.db, &run_id, "Q", None, &self.kind, None, ws)
            .await
            .expect("insert run");
        queue_crud::enqueue_task(
            &self.db,
            &run_id,
            &run_id,
            None,
            &TaskSpec::Custom {
                kind: self.kind.clone(),
                payload: json!({}),
            },
            None,
            agentic_core::airconductor::TaskScope::Global,
        )
        .await
        .expect("enqueue");
        for table in ["agentic_runs", "agentic_task_queue"] {
            let key = if table == "agentic_runs" {
                "id"
            } else {
                "task_id"
            };
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    format!(
                        "UPDATE {table} SET created_at = created_at - make_interval(secs => $1), \
                         updated_at = updated_at - make_interval(secs => $1) WHERE {key} = $2"
                    ),
                    [age_secs.into(), run_id.clone().into()],
                ))
                .await
                .expect("age the run");
        }
        run_id
    }

    /// The latency worker's pass, for one workspace.
    pub(crate) async fn pass(&self, ws: Uuid) {
        let platform: Arc<dyn PlatformContext> = Arc::new(FakePlatform);
        agentic_pipeline::recovery::recover_pending_global_runs(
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

    /// Runs of this lane that a driver holds now.
    pub(crate) async fn leased(&self) -> i64 {
        #[derive(FromQueryResult)]
        struct Row {
            n: i64,
        }
        Row::find_by_statement(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT count(*)::bigint AS n FROM agentic_runs \
             WHERE source_type = $1 AND driver_id IS NOT NULL",
            [self.kind.clone().into()],
        ))
        .one(&self.db)
        .await
        .unwrap()
        .map_or(0, |r| r.n)
    }

    async fn stat(&self) -> lanes::LaneStat {
        lanes::lane_stats(&self.db, self.registry.lanes())
            .await
            .expect("lane stats")
            .into_iter()
            .find(|s| s.lane == self.name)
            .expect("the lane is in its own map")
    }

    pub(crate) async fn wait_started(&self, run_id: &str) {
        let gate = self.gate.clone();
        let run_id = run_id.to_string();
        wait_until("the run to be started", move || gate.has_started(&run_id)).await;
    }

    /// Wait until `run_id` has ended: a run that ends gives up its lease.
    pub(crate) async fn wait_ended(&self, run_id: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            let run = crud::get_run(&self.db, run_id).await.unwrap().expect("run");
            if run.driver_id.is_none() && run.task_status.as_deref() == Some("done") {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{run_id} never ended: {:?} held by {:?}",
                run.task_status,
                run.driver_id
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The run was held: no lease, no budget spent, nothing started, and its
    /// row still waits in the queue.
    pub(crate) async fn assert_held(&self, run_id: &str) {
        let run = crud::get_run(&self.db, run_id).await.unwrap().expect("run");
        assert_eq!(run.driver_id, None, "a held run was leased");
        assert_eq!(run.attempt, 0, "a held run spent recovery budget");
        assert!(!self.gate.has_started(run_id), "a held run was started");
        let entry = queue_crud::get_queue_entry(&self.db, run_id)
            .await
            .unwrap()
            .expect("queue entry");
        assert_eq!(entry.queue_status, "queued", "a held run left the queue");
    }

    /// Lift the limit and let everything finish, so nothing of this test is
    /// left holding a place or a row.
    pub(crate) async fn finish(&self) {
        self.limit(None, None).await;
        self.gate.open().await;
        self.db
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "DELETE FROM agentic_queue_lane_limits WHERE lane = $1",
                [self.name.clone().into()],
            ))
            .await
            .expect("remove the limit row");
    }
}

pub(crate) async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_lane_holds_the_next_run_until_a_place_frees() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let lane = Lane::new(&db);
    lane.limit(Some(1), None).await;
    let (one, two) = (Uuid::new_v4(), Uuid::new_v4());
    let first = lane.seed(one, 60).await;
    let second = lane.seed(two, 30).await;

    lane.pass(one).await;
    lane.wait_started(&first).await;
    lane.pass(two).await;
    lane.assert_held(&second).await;
    let stat = lane.stat().await;
    assert_eq!((stat.in_flight, stat.waiting), (1, 1), "{stat:?}");
    assert!(stat.oldest_wait_secs >= 30, "{stat:?}");

    // The place frees when the first run ends, and the held run takes it.
    lane.gate.open().await;
    lane.wait_ended(&first).await;
    lane.pass(two).await;
    lane.wait_started(&second).await;
    lane.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_workspace_keeps_to_its_share_while_another_starts() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let lane = Lane::new(&db);
    lane.limit(None, Some(1)).await;
    let (busy, other) = (Uuid::new_v4(), Uuid::new_v4());
    let older = lane.seed(busy, 60).await;
    let younger = lane.seed(busy, 30).await;
    let theirs = lane.seed(other, 10).await;

    // One pass over the busy workspace takes its oldest run and no more.
    lane.pass(busy).await;
    lane.wait_started(&older).await;
    lane.assert_held(&younger).await;
    lane.pass(busy).await;
    lane.assert_held(&younger).await;

    // The lane itself has no limit, so the other workspace starts.
    lane.pass(other).await;
    lane.wait_started(&theirs).await;
    lane.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_lane_starts_nothing_and_lifting_the_limit_starts_it() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let lane = Lane::new(&db);
    lane.limit(Some(0), None).await;
    let ws = Uuid::new_v4();
    let run = lane.seed(ws, 60).await;

    lane.pass(ws).await;
    lane.assert_held(&run).await;

    lane.limit(None, None).await;
    lane.pass(ws).await;
    lane.wait_started(&run).await;
    lane.finish().await;
}

/// The selection reads a snapshot, so passes that tick together all see room.
/// The lease is what holds the limit: six passes at once, two places.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn passes_ticking_together_never_lease_past_the_limit() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let lane = Lane::new(&db);
    lane.limit(Some(2), None).await;
    let mut workspaces = Vec::new();
    for _ in 0..6 {
        let ws = Uuid::new_v4();
        lane.seed(ws, 60).await;
        workspaces.push(ws);
    }

    // A pass that finds the lane's lock taken leaves its run for the next
    // tick, so one round may lease fewer than two. No round may lease more.
    let mut rounds = 0;
    while lane.leased().await < 2 {
        rounds += 1;
        assert!(rounds <= 100, "two places were never filled");
        futures::future::join_all(workspaces.iter().map(|ws| lane.pass(*ws))).await;
        assert!(lane.leased().await <= 2, "leased past the limit");
    }
    for _ in 0..3 {
        futures::future::join_all(workspaces.iter().map(|ws| lane.pass(*ws))).await;
        assert_eq!(lane.leased().await, 2, "the lane is full at two");
    }
    let gate = lane.gate.clone();
    wait_until("both leased runs to be started", move || {
        gate.started().len() == 2
    })
    .await;
    assert_eq!(lane.gate.started().len(), 2);
    lane.finish().await;
}

/// The same race with one place and eight passes at once, over thirty lanes.
/// Without the lane's lock each pass counts an empty lane before any other
/// has committed its lease: with the lock removed, six to eight runs took the
/// one place, on every run of this test.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_two_passes_take_the_last_place() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    for round in 0..30 {
        let lane = Lane::new(&db);
        lane.limit(Some(1), None).await;
        let mut workspaces = Vec::new();
        for _ in 0..8 {
            let ws = Uuid::new_v4();
            lane.seed(ws, 60).await;
            workspaces.push(ws);
        }
        futures::future::join_all(workspaces.iter().map(|ws| lane.pass(*ws))).await;
        let leased = lane.leased().await;
        assert!(leased <= 1, "round {round}: {leased} runs took one place");
        lane.finish().await;
    }
}
