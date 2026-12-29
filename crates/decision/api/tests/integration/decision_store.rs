//! Decision run persistence against a real database. Lives here, not in `store/tests.rs`:
//! `--lib` tests have no database (`common::fresh_db` is integration-only).

use std::collections::BTreeMap;

use oxy_api_decision::decision::store::{self, Claim, NewCandidate, NewRun, Outcome};
use oxy_decision::hooks::{BatchKey, BatchTotals, LevelKey, LevelTotals};
use serde_json::json;
use uuid::Uuid;

use crate::common::{Schema, fresh_db};

fn new_run() -> NewRun {
    NewRun {
        run_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        revision_id: Uuid::new_v4(),
        decision_name: "pricing".into(),
        app_slug: None,
        environment: None,
        mode: "optimize".into(),
        seed: -1,
        spec_hash: "s".into(),
        control_schema_revision: None,
        module_hash: "m".into(),
        initial_state_hash: "i".into(),
        current_parameters_hash: "c".into(),
        inputs_as_of: json!({}),
        parameter_space: json!({}),
        budgets: json!({}),
        request: json!({}),
    }
}

fn totals(candidates: &[usize], scenarios: &[u32], metrics: &[(&str, f64)]) -> BatchTotals {
    candidates
        .iter()
        .map(|c| {
            let per_scenario = scenarios
                .iter()
                .map(|s| {
                    let m: BTreeMap<String, f64> =
                        metrics.iter().map(|(k, v)| (k.to_string(), *v)).collect();
                    (*s, m)
                })
                .collect();
            (*c, per_scenario)
        })
        .collect()
}

fn key(candidates: &[usize], scenarios: &[u32]) -> BatchKey {
    BatchKey {
        candidates: candidates.to_vec(),
        scenarios: scenarios.to_vec(),
    }
}

fn candidate() -> NewCandidate {
    NewCandidate {
        ordinal: 0,
        role: "baseline".into(),
        parameters: json!({"p": 1}),
        scenarios_scored: 2,
        score: json!({}),
        metrics: json!({}),
        vs_baseline: None,
    }
}

#[tokio::test]
async fn save_then_load_batch_roundtrips() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    // A value that single precision would mangle.
    let t = totals(
        &[0, 3],
        &[1, 2],
        &[("profit", 0.1 + 0.2), ("units", 1e-300)],
    );
    store::save_batch(&db, store::Claimant::no_claim(id), &t)
        .await
        .unwrap();
    let loaded = store::load_batch(&db, id, &key(&[0, 3], &[1, 2]))
        .await
        .unwrap();
    assert_eq!(loaded, Some(t));
}

#[tokio::test]
async fn load_batch_is_none_when_one_pair_missing() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    store::save_batch(
        &db,
        store::Claimant::no_claim(id),
        &totals(&[0], &[1, 2], &[("profit", 1.0)]),
    )
    .await
    .unwrap();
    // (0, 3) was never saved.
    assert_eq!(
        store::load_batch(&db, id, &key(&[0], &[1, 2, 3]))
            .await
            .unwrap(),
        None
    );
    // A different run's rows do not count.
    assert_eq!(
        store::load_batch(&db, Uuid::new_v4(), &key(&[0], &[1]))
            .await
            .unwrap(),
        None
    );
}

/// A key is the set of pairs to look up, not the batch they were saved in: one covering two
/// saved batches loads both, and one naming part of a saved batch loads that part.
#[tokio::test]
async fn load_batch_ignores_how_the_pairs_were_batched() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    let first = totals(&[0], &[1, 2], &[("profit", 1.5)]);
    let second = totals(&[1], &[1, 2], &[("profit", 2.5)]);
    for batch in [&first, &second] {
        assert!(
            store::save_batch(&db, store::Claimant::no_claim(id), batch)
                .await
                .unwrap()
        );
    }
    let both: BatchTotals = first.into_iter().chain(second).collect();
    assert_eq!(
        store::load_batch(&db, id, &key(&[0, 1], &[1, 2]))
            .await
            .unwrap(),
        Some(both)
    );
    assert_eq!(
        store::load_batch(&db, id, &key(&[1], &[2])).await.unwrap(),
        Some(totals(&[1], &[2], &[("profit", 2.5)]))
    );
}

#[tokio::test]
async fn save_batch_twice_is_idempotent() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    let t = totals(&[0], &[1], &[("profit", 2.5)]);
    store::save_batch(&db, store::Claimant::no_claim(id), &t)
        .await
        .unwrap();
    store::save_batch(&db, store::Claimant::no_claim(id), &t)
        .await
        .unwrap();
    assert_eq!(
        store::load_batch(&db, id, &key(&[0], &[1])).await.unwrap(),
        Some(t)
    );
}

#[tokio::test]
async fn terminal_write_is_first_wins() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    assert_eq!(
        store::mark_running(&db, store::Claimant::no_claim(id))
            .await
            .unwrap(),
        Claim::Claimed
    );
    let out = Outcome {
        candidates: vec![candidate()],
        batches_done: 1,
        ..Default::default()
    };
    assert!(
        store::finish_run(&db, store::Claimant::no_claim(id), out)
            .await
            .unwrap()
    );
    // Later writes lose and change nothing.
    assert!(!store::fail_run(&db, id, "late".into()).await.unwrap());
    assert!(!store::cancel_run(&db, id).await.unwrap());
    assert_eq!(
        store::mark_running(&db, store::Claimant::no_claim(id))
            .await
            .unwrap(),
        Claim::AlreadyClosed
    );
    let row = store::get_run(&db, id).await.unwrap().unwrap();
    assert_eq!(row.status, "done");
    assert_eq!(row.error, None);
    assert_eq!(store::list_candidates(&db, id).await.unwrap().len(), 1);
}

/// Ruling R16: a re-claim keeps the run's first `started_at`, so wall time counts from the
/// run's original start and a crash-looping run cannot outlive its wall budget.
#[tokio::test]
async fn reclaim_keeps_the_first_started_at() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    assert_eq!(
        store::mark_running(&db, store::Claimant::no_claim(id))
            .await
            .unwrap(),
        Claim::Claimed
    );
    let first = store::get_run(&db, id).await.unwrap().unwrap().started_at;
    assert!(first.is_some());
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert_eq!(
        store::mark_running(&db, store::Claimant::no_claim(id))
            .await
            .unwrap(),
        Claim::Claimed,
        "a running run is claimable again (a crashed attempt's)"
    );
    let again = store::get_run(&db, id).await.unwrap().unwrap();
    assert_eq!(again.status, "running");
    assert_eq!(again.started_at, first, "the first start stands");
}

/// DE-07: once a later claim holds the run, the attempt it took over writes nothing: not
/// its claim, pins, progress, checkpoints or terminal write. The holder's writes land.
#[tokio::test]
async fn a_superseded_claim_writes_nothing() {
    use store::{Claimant, PinnedInputs};
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    let (old, new) = (
        Claimant {
            run_id: id,
            claim: 1,
        },
        Claimant {
            run_id: id,
            claim: 2,
        },
    );
    assert_eq!(store::mark_running(&db, old).await.unwrap(), Claim::Claimed);
    assert_eq!(store::mark_running(&db, new).await.unwrap(), Claim::Claimed);
    assert_eq!(
        store::mark_running(&db, old).await.unwrap(),
        Claim::Superseded,
        "an older claim cannot take the run back"
    );
    let pinned = |hash: &str| PinnedInputs {
        seed: 1,
        spec_hash: "s".into(),
        control_schema_revision: None,
        module_hash: "m".into(),
        initial_state_hash: hash.into(),
        current_parameters_hash: "c".into(),
        inputs_as_of: json!({}),
        parameter_space: json!({}),
        issued_at: chrono::DateTime::UNIX_EPOCH,
    };
    assert!(!store::pin_inputs(&db, old, pinned("old")).await.unwrap());
    assert!(store::pin_inputs(&db, new, pinned("new")).await.unwrap());
    assert!(!store::pin_entities(&db, old, &["A".into()]).await.unwrap());
    assert!(store::pin_entities(&db, new, &["B".into()]).await.unwrap());
    assert!(
        store::pin_entities(&db, new, &["C".into()]).await.unwrap(),
        "the holder's second pin is not refused; it keeps the first keys"
    );
    assert!(!store::record_progress(&db, old, 9, Some(9)).await.unwrap());
    assert!(store::record_progress(&db, new, 1, Some(2)).await.unwrap());
    let batch = totals(&[0], &[1], &[("profit", 1.0)]);
    assert!(!store::save_batch(&db, old, &batch).await.unwrap());
    assert!(
        store::load_batch(&db, id, &key(&[0], &[1]))
            .await
            .unwrap()
            .is_none(),
        "a refused save stores nothing"
    );
    assert!(store::save_batch(&db, new, &batch).await.unwrap());
    let out = || Outcome {
        candidates: vec![candidate()],
        batches_done: 1,
        ..Default::default()
    };
    assert!(!store::finish_run(&db, old, out()).await.unwrap());
    assert!(!store::fail_held(&db, old, "stale".into()).await.unwrap());
    assert!(!store::cancel_held(&db, old).await.unwrap());
    let row = store::get_run(&db, id).await.unwrap().unwrap();
    assert_eq!((row.status.as_str(), row.claim_epoch), ("running", Some(2)));
    assert_eq!(row.initial_state_hash, "new");
    assert_eq!(row.entities, Some(json!(["B"])));
    assert_eq!((row.batches_done, row.batches_planned), (1, Some(2)));
    assert!(store::list_candidates(&db, id).await.unwrap().is_empty());
    assert!(store::finish_run(&db, new, out()).await.unwrap());
    assert_eq!(
        store::get_run(&db, id).await.unwrap().unwrap().status,
        "done"
    );
}

/// The cancel route and `reconcile` close a run whoever holds it.
#[tokio::test]
async fn a_stop_closes_a_run_whoever_holds_it() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    let who = store::Claimant {
        run_id: id,
        claim: 7,
    };
    assert_eq!(store::mark_running(&db, who).await.unwrap(), Claim::Claimed);
    assert!(store::cancel_run(&db, id).await.unwrap());
    assert_eq!(
        store::mark_running(&db, who).await.unwrap(),
        Claim::AlreadyClosed
    );
}

/// Two entities' totals of `profit` on each of `scenarios`, different everywhere.
fn level(scenarios: &[u32]) -> LevelTotals {
    (scenarios.iter())
        .map(|s| {
            // Values single precision would mangle, and one with no decimal form.
            let values = vec![0.1 + 0.2 + f64::from(*s), 1e-300];
            (*s, BTreeMap::from([("profit".to_string(), values)]))
        })
        .collect()
}

fn level_key(level: usize, scenarios: &[u32]) -> LevelKey {
    LevelKey {
        level,
        scenarios: scenarios.to_vec(),
    }
}

/// DE-24: a level loads bit for bit, whatever batches it was saved in; what is not stored is
/// left out. Its rows are no candidate's, whose id may be the level's number.
#[tokio::test]
async fn a_level_loads_per_scenario() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    let who = store::Claimant::no_claim(id);
    store::queue_run(&db, run).await.unwrap();
    for scenarios in [[1, 2], [3, 4], [3, 4]] {
        let saved = store::save_level(&db, who, 5, &level(&scenarios)).await;
        assert!(saved.unwrap());
    }
    let load = async |at: usize, scenarios: &[u32]| {
        let key = level_key(at, scenarios);
        store::load_level(&db, id, &key).await.unwrap()
    };
    assert_eq!(load(5, &[1, 2, 3, 4]).await, level(&[1, 2, 3, 4]));
    assert_eq!(load(5, &[2, 3]).await, level(&[2, 3]));
    assert_eq!(load(5, &[4, 9]).await, level(&[4]), "9 was never saved");
    assert_eq!(load(4, &[1]).await, LevelTotals::new());
    let candidate = store::load_batch(&db, id, &key(&[5], &[1])).await.unwrap();
    assert_eq!(candidate, None);
    let past = store::save_level(&db, who, usize::MAX, &level(&[1])).await;
    assert!(past.is_err(), "no id for it");
}

/// DE-07 with DE-24: an attempt a later claim took over saves no level, and a refused close
/// removes none of the holder's.
#[tokio::test]
async fn a_superseded_claim_touches_no_level() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    let claim = |claim| store::Claimant { run_id: id, claim };
    let (old, new) = (claim(1), claim(2));
    store::mark_running(&db, old).await.unwrap();
    store::mark_running(&db, new).await.unwrap();
    let stored = async || {
        let key = level_key(0, &[1]);
        store::load_level(&db, id, &key).await.unwrap()
    };
    assert!(!store::save_level(&db, old, 0, &level(&[1])).await.unwrap());
    assert_eq!(stored().await, LevelTotals::new());
    assert!(store::save_level(&db, new, 0, &level(&[1])).await.unwrap());
    assert!(!store::fail_held(&db, old, "stale".into()).await.unwrap());
    assert!(!store::cancel_held(&db, old).await.unwrap());
    let refused = store::finish_run(&db, old, Outcome::default()).await;
    assert!(!refused.unwrap());
    assert_eq!(stored().await, level(&[1]));
    assert!(store::fail_held(&db, new, "broke".into()).await.unwrap());
    assert_eq!(stored().await, LevelTotals::new());
}
