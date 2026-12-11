//! DE-01: the heartbeat cancels a task whose queue claim it lost (reaped, or taken by a
//! re-claim). That cancel is not a person's Stop, so the run ends with no terminal write and
//! its row stays claimable for the re-claim; only a Stop closes it `cancelled`.

use std::sync::Arc;
use std::time::Duration;

use oxy_api_decision::decision::{Mode, store};

use super::fake::Script;
use super::harness::{CALLS_PER_BATCH, executor, payload, row, setup, start};
use super::isolation::isolated;
use super::seed;

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_a_lost_claim_leaves_the_run_to_its_re_claim() {
    let (db, w) = setup().await;
    let (reached_tx, reached_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel();
    let script = Arc::new(Script {
        pause_on: Some((2 * CALLS_PER_BATCH + 1, reached_tx.into(), go_rx.into())),
        ..Script::default()
    });
    let run_id = seed::queue(&db, &w, "optimize").await;
    let mut task = start(
        &executor(&db, &script),
        &payload(&w, run_id, Mode::Optimize),
    )
    .await;
    tokio::task::spawn_blocking(move || reached_rx.recv_timeout(Duration::from_secs(60)))
        .await
        .unwrap()
        .expect("the run reaches its third batch");
    // The heartbeat's `on_lost_claim`: the token, and nothing else.
    task.cancel.cancel();
    go_tx.send(()).unwrap();
    task.outcomes.recv().await.expect("an outcome");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "running", "no one asked it to stop");
    assert!(r.finished_at.is_none());
    assert_eq!(
        r.batches_done, 2,
        "its finished batches stand for the re-claim"
    );
    assert_eq!(
        store::mark_running(&db, store::Claimant::no_claim(run_id))
            .await
            .unwrap(),
        store::Claim::Claimed,
        "the re-claim takes it"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_an_isolated_run_whose_claim_is_lost_stays_claimable() {
    let (db, w) = setup().await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    let mut task = start(&isolated(&db, "slow", 2048), &p).await;
    for _ in 0..200 {
        if row(&db, run_id).await.status == "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    task.cancel.cancel();
    task.outcomes.recv().await.expect("an outcome");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "running", "no one asked it to stop");
    assert_eq!(
        store::mark_running(&db, store::Claimant::no_claim(run_id))
            .await
            .unwrap(),
        store::Claim::Claimed
    );
}
