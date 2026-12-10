//! DE-06: a run's deadline and its cancel bound the work before the module opens (listing
//! the entities, reading and fitting the platform inputs), not only the engine. An input
//! read that never returns is the case: the run still ends at its deadline, on a Stop, or
//! (a lost claim) with no terminal write, in this process and in a child of its own.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::TaskOutcome;
use chrono::NaiveDateTime;
use oxy_api_decision::decision::inputs::{SeriesQuery, SeriesReader, SeriesReaders};
use oxy_api_decision::decision::{Mode, store};
use tokio::sync::oneshot;

use super::fake::Script;
use super::harness::{executor, payload, row, setup, start, stop};
use super::inputs::empirical_demand;
use super::isolation::isolation;
use super::seed;

/// Tells `reached` (once) that a read began, then never answers: a warehouse read that hangs.
struct Hung(Arc<Mutex<Option<oneshot::Sender<()>>>>);

impl Hung {
    async fn hang<T>(&self) -> T {
        if let Some(tx) = self.0.lock().unwrap().take() {
            let _ = tx.send(());
        }
        std::future::pending().await
    }
}

#[async_trait::async_trait]
impl SeriesReader for Hung {
    async fn series(
        &self,
        _: SeriesQuery<'_>,
    ) -> Result<BTreeMap<String, Vec<(NaiveDateTime, f64)>>, String> {
        self.hang().await
    }

    async fn attribute(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        self.hang().await
    }
}

/// Readers whose every read hangs; the first tells `reached`.
pub(super) fn hung_readers(reached: Option<oneshot::Sender<()>>) -> SeriesReaders {
    let reached = Arc::new(Mutex::new(reached));
    Arc::new(move |_| Box::new(Hung(reached.clone())))
}

/// The run's outcome. The guard fails the test rather than leave it hanging when the run
/// does not stop; nothing here waits on it to pass.
async fn outcome(task: &mut ExecutingTask) -> TaskOutcome {
    tokio::time::timeout(Duration::from_secs(120), task.outcomes.recv())
        .await
        .expect("the run ends while its input read still hangs")
        .expect("an outcome")
}

/// A run held in its input read: started, and reading.
async fn held_in_its_read(
    db: &sea_orm::DatabaseConnection,
    w: &seed::World,
) -> (uuid::Uuid, ExecutingTask) {
    empirical_demand(db, w).await;
    let run_id = seed::queue(db, w, "optimize").await;
    let (reached_tx, reached_rx) = oneshot::channel();
    let x = executor(db, &Arc::new(Script::default()))
        .with_series_readers(hung_readers(Some(reached_tx)));
    let task = start(&x, &payload(w, run_id, Mode::Optimize)).await;
    tokio::time::timeout(Duration::from_secs(120), reached_rx)
        .await
        .expect("the run reaches its input read")
        .expect("the reader tells it began");
    (run_id, task)
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_a_hung_input_read_ends_at_the_deadline() {
    let (db, w) = setup().await;
    empirical_demand(&db, &w).await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    let mut p = payload(&w, run_id, Mode::Optimize);
    p.budgets.wall_seconds = Some(1);
    let x = executor(&db, &Arc::new(Script::default())).with_series_readers(hung_readers(None));
    let mut task = start(&x, &p).await;
    let got = outcome(&mut task).await;
    assert!(matches!(got, TaskOutcome::Done { .. }), "{got:?}");
    let r = row(&db, run_id).await;
    assert_eq!(
        (r.status.as_str(), r.partial_reason.as_deref()),
        ("partial", Some("wall_time: no batch finished")),
        "error: {:?}",
        r.error
    );
    assert!(
        store::list_candidates(&db, run_id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_a_stop_during_a_hung_input_read_ends_cancelled() {
    let (db, w) = setup().await;
    let (run_id, mut task) = held_in_its_read(&db, &w).await;
    stop(&db, run_id).await;
    task.cancel.cancel();
    let got = outcome(&mut task).await;
    assert!(matches!(got, TaskOutcome::Cancelled), "{got:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "cancelled");
    assert!(r.error.is_none(), "{:?}", r.error);
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_a_lost_claim_during_a_hung_input_read_writes_nothing() {
    let (db, w) = setup().await;
    let (run_id, mut task) = held_in_its_read(&db, &w).await;
    // The heartbeat's `on_lost_claim`: the token, and nothing else.
    task.cancel.cancel();
    let got = outcome(&mut task).await;
    assert!(matches!(got, TaskOutcome::Cancelled), "{got:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "running", "no one asked it to stop");
    assert!(r.finished_at.is_none() && r.partial_reason.is_none());
    assert_eq!(
        store::mark_running(&db, store::Claimant::no_claim(run_id))
            .await
            .unwrap(),
        store::Claim::Claimed,
        "the re-claim takes it"
    );
}

/// A child whose input read hangs, supervised with a term grace no test outlasts: only the
/// child's own stop can end it in time.
fn hung_child(db: &sea_orm::DatabaseConnection) -> oxy_api_decision::decision::DecisionRunExecutor {
    let mut iso = isolation("hung_input", 2048);
    iso.term_grace = Duration::from_secs(3600);
    executor(db, &Arc::new(Script::default())).isolated(Some(iso))
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_an_isolated_hung_input_read_ends_at_the_deadline() {
    let (db, w) = setup().await;
    empirical_demand(&db, &w).await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    let mut p = payload(&w, run_id, Mode::Optimize);
    p.budgets.wall_seconds = Some(1);
    let mut task = start(&hung_child(&db), &p).await;
    let got = outcome(&mut task).await;
    assert!(matches!(got, TaskOutcome::Done { .. }), "{got:?}");
    let r = row(&db, run_id).await;
    assert_eq!(
        (r.status.as_str(), r.partial_reason.as_deref()),
        ("partial", Some("wall_time: no batch finished")),
        "error: {:?}",
        r.error
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_an_isolated_stop_during_a_hung_input_read_ends_cancelled() {
    let (db, w) = setup().await;
    empirical_demand(&db, &w).await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    let mut task = start(&hung_child(&db), &payload(&w, run_id, Mode::Optimize)).await;
    // Once the child holds the run (its claim moved the row), ask it to stop.
    for _ in 0..400 {
        if row(&db, run_id).await.status == "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop(&db, run_id).await;
    task.cancel.cancel();
    let got = outcome(&mut task).await;
    assert!(matches!(got, TaskOutcome::Cancelled), "{got:?}");
    assert_eq!(row(&db, run_id).await.status, "cancelled");
}
