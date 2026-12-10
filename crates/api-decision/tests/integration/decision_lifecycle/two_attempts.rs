//! DE-07: two live attempts at one run. A lost claim (DE-01) or a slow stop leaves the old
//! attempt running while the re-claim starts; whatever the old one writes after that must
//! not land, or one answer mixes two loader snapshots (ruling R-a4).

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentic_core::delegation::TaskOutcome;
use oxy_api_decision::decision::Mode;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::fake::Script;
use super::harness::{
    CALLS_PER_BATCH, candidates, executor, payload, row, run, setup, start_claimed,
};
use super::seed::{self, World};

/// The stock the re-claim reads; the old attempt read 0 before the source moved on.
const NEW_STOCK: f64 = 50.0;

/// A pause in the fake module: the test hears when it is reached and says when to go on.
struct Gate {
    reached: Receiver<()>,
    go: Sender<()>,
}

/// A [`Gate`], and the halves the fake module holds.
fn gate() -> (Gate, Mutex<Sender<()>>, Mutex<Receiver<()>>) {
    let (reached_tx, reached) = channel();
    let (go, go_rx) = channel();
    (Gate { reached, go }, reached_tx.into(), go_rx.into())
}

impl Gate {
    async fn reached(self, what: &'static str) -> Sender<()> {
        let Gate { reached, go } = self;
        let waited = move || reached.recv_timeout(Duration::from_secs(60)).expect(what);
        tokio::task::spawn_blocking(waited).await.unwrap();
        go
    }
}

/// A clean run over the re-claim's snapshot: what the run must answer.
async fn reference(db: &DatabaseConnection, w: &World) -> Uuid {
    let clean = Arc::new(Script::default());
    *clean.initial_stock.lock().unwrap() = NEW_STOCK;
    let id = seed::queue(db, w, "optimize").await;
    run(&executor(db, &clean), &payload(w, id, Mode::Optimize)).await;
    id
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_a_stale_attempt_cannot_mix_its_snapshot_into_the_re_claim() {
    let (db, w) = setup().await;
    let reference = reference(&db, &w).await;
    let ((old_gate, old_reached, old_go), (new_gate, new_reached, new_go)) = (gate(), gate());
    let script = Arc::new(Script {
        // The old attempt stops inside `initialState`, having read stock 0, before it pins.
        initial_pause: Some((old_reached, old_go)),
        // The re-claim stops on its second batch's first call: its first batch is saved.
        pause_on: Some((CALLS_PER_BATCH + 1, new_reached, new_go)),
        ..Script::default()
    });
    let x = executor(&db, &script);
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);

    let mut old = start_claimed(&x, &p, 1).await;
    let old_go = old_gate.reached("the old attempt reads its loaders").await;
    // Its claim is lost; the source moves on; the re-claim reads the new snapshot.
    *script.initial_stock.lock().unwrap() = NEW_STOCK;
    let mut new = start_claimed(&x, &p, 2).await;
    let new_go = new_gate.reached("the re-claim saves its first batch").await;
    let pinned = row(&db, run_id).await.initial_state_hash;
    assert!(!pinned.is_empty(), "the re-claim pinned its snapshot");

    // The old attempt wakes up, still believing the run is unpinned.
    old_go.send(()).unwrap();
    let ended = old
        .outcomes
        .recv()
        .await
        .expect("the old attempt's outcome");
    assert!(
        matches!(ended, TaskOutcome::Cancelled),
        "the stale attempt ends as a lost claim does, with no terminal write: {ended:?}"
    );
    let stale_wrote = row(&db, run_id).await.initial_state_hash;
    assert_eq!(
        stale_wrote, pinned,
        "a stale attempt overwrote the run's pinned snapshot"
    );

    new_go.send(()).unwrap();
    new.outcomes.recv().await.expect("the re-claim's outcome");
    let r = row(&db, run_id).await;
    assert_eq!((r.initial_state_hash, r.status.as_str()), (pinned, "done"));
    let (got, want) = (
        candidates(&db, run_id).await,
        candidates(&db, reference).await,
    );
    assert_eq!(got, want, "the answer is the re-claim's snapshot alone");
}
