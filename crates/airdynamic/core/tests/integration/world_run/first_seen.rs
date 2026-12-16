//! A `first_seen` target (ruling 11) through `run_world`, restated at the same `now`. The
//! committed read hands the newest version and the earliest settled one in separate fields
//! (Task 11 review ruling), so neither a re-run nor a restatement back to the earliest value
//! depends on the order a store lists tied rows in.

use super::rerun::new_rows;
use super::*;

/// The toy world with `units` declared `first_seen`.
async fn first_seen_toy() -> World {
    let mut def = toy_def();
    def.targets[0].first_seen = true;
    seed_toy(World::new(def)).await
}

/// The toy cells with A102 replaced by `a102`.
fn with_a102(a102: Cell) -> [Cell; 6] {
    let mut cells = TOY_CELLS;
    cells[1] = a102;
    cells
}

/// The (obs_version, kind) of every observation `a` appended.
fn appended_versions(a: &Appended) -> Vec<([u8; 16], CensorKind)> {
    let o = &a.observations;
    (0..o.len())
        .map(|i| (o.obs_version[i], o.kind[i]))
        .collect()
}

#[tokio::test]
async fn first_seen_same_now_restatements() {
    let w = first_seen_toy().await;
    w.run().await.unwrap();
    let right30 = obs_version(30.0, f64::INFINITY, CensorKind::Right);
    let exact35 = obs_version(35.0, 35.0, CensorKind::Exact);

    w.observe(&with_a102(Cell::exact("A", 102, 35.0)));
    w.run().await.unwrap();
    let restated = w.last_score_run();
    assert_eq!(
        appended_versions(&restated),
        vec![(exact35, CensorKind::Exact)]
    );
    assert!(
        restated
            .findings
            .check
            .contains(&CheckCode::MutatedFirstSeen),
        "{:?}",
        restated.findings
    );

    w.run().await.unwrap();
    let rerun = w.last_score_run();
    assert_eq!(new_rows(&rerun), 0, "a re-run adds nothing: {rerun:?}");

    w.observe(&TOY_CELLS);
    w.run().await.unwrap();
    let back = w.last_score_run();
    assert_eq!(
        appended_versions(&back),
        vec![(right30, CensorKind::Right)],
        "a restatement back to the earliest value is appended"
    );

    w.run().await.unwrap();
    assert_eq!(new_rows(&w.last_score_run()), 0, "and settles");
    let winner = w.store.scored(WS, "toy")[&pusher_id(102)];
    assert_eq!(
        winner,
        (CensorKind::Right, right30),
        "scored on the first settled"
    );
}
