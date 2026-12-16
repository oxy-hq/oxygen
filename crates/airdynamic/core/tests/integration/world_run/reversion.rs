//! A changed re-send of a scored prediction is a new version under the same id (design §11.1),
//! so the next run re-scores it, exactly once.

use super::rerun::new_rows;
use super::*;

#[tokio::test]
async fn changed_resend_is_rescored_once() {
    let w = toy().await;
    w.run().await.unwrap();
    let first = w.last_score_run();
    let i = row(&first.scores, "pusher", "A", 102);
    assert_eq!(first.scores.point[i], 20.0, "the first version's median");

    let mut changed = pusher_rows(&["A"], 102);
    changed.q = vec![12.0, 22.0, 44.0];
    let out = record_predictions(&w.record_ports(), &w.record_call(), changed)
        .await
        .unwrap();
    assert_eq!(out.accepted, 1, "{:?}", out.rejected);

    w.run().await.unwrap();
    let rescored = w.last_score_run();
    let s = &rescored.scores;
    assert_eq!(s.prediction, vec![pusher_id(102)], "only the new version");
    assert_eq!(s.point[0], 22.0, "scored against the new median");
    assert_eq!(s.pred_recorded_at[0], NOW, "the new version's recorded_at");

    w.run().await.unwrap();
    assert_eq!(new_rows(&w.last_score_run()), 0, "a third run adds nothing");
}
