//! Staleness by dependency: a score is stale when any observation it read changed, not only
//! its own (the seasonal reference's past value, the `given:` row's occurrence key).

use super::*;

#[test]
fn restated_past_rescores_the_seasonal_reference() {
    let rows = [
        exact("units", "A", 101, 15.0),
        exact("units", "A", 103, 20.0),
    ];
    let first = run(&prior_with(vec![], &[]), &l1_with(&rows), &L2Out::default());
    let id = ref_id("ref:seasonal_naive", "units", "A", 103);
    assert!(close(first.scores.point[row_of(&first.scores, id)], 15.0));

    let mut prior = prior_with(vec![], &rows);
    prior.scored = scored_from(&first.scores);
    let l1 = l1_with(&[exact("units", "A", 101, 18.0)]);
    let out = run(&prior, &l1, &L2Out::default());
    let s = &out.scores;
    let i = row_of(s, id);
    assert!(
        close(s.point[i], 18.0),
        "the restated value one season back"
    );
    assert!(close(s.residual[i], 2.0));
    assert_eq!(
        s.obs_observed_at[i], OLD,
        "its own observation did not change"
    );
    // A103's own and zero-reference scores read nothing that changed.
    assert!(
        !s.prediction
            .contains(&ref_id("ref:zero", "units", "A", 103))
    );
}

#[test]
fn occurrence_restatement_rescores_the_given_row() {
    let preds_ = vec![preds(&[P::pusher("size", "A", 101)])];
    let rows = [
        ("sold", "A", 101, 1.0, 1.0, CensorKind::Exact),
        exact("size", "A", 101, 15.0),
    ];
    let first = run(
        &prior_with(preds_.clone(), &[]),
        &l1_with(&rows),
        &L2Out::default(),
    );
    let id = pid("pusher", "size", "A", 101);
    row_of(&first.scores, id);

    let mut prior = prior_with(preds_, &rows);
    prior.scored = scored_from(&first.scores);
    let l1 = l1_with(&[("sold", "A", 101, 0.5, 1.0, CensorKind::Interval)]);
    let out = run(&prior, &l1, &L2Out::default());
    let i = row_of(&out.scores, id);
    assert_eq!(
        out.scores.obs_version[i],
        obs_version(15.0, 15.0, CensorKind::Exact)
    );
}

/// The reader's view over runs in order: per id, the newest row (`obs_observed_at`, then the
/// later run, as `scored_at` then `run_id` order it), retractions included.
fn winners(runs: &[&L3Out]) -> BTreeMap<[u8; 16], Full> {
    let mut best: BTreeMap<[u8; 16], ((i64, usize), Full)> = BTreeMap::new();
    for (r, out) in runs.iter().enumerate() {
        for f in full_rows(out) {
            let order = (f.obs_observed_at, r);
            if best.get(&f.id).is_none_or(|(o, _)| *o < order) {
                best.insert(f.id, (order, f));
            }
        }
    }
    best.into_iter().map(|(id, (_, f))| (id, f)).collect()
}

/// [`winners`] with retractions (kind `closed`) dropped: what a reader shows.
fn view(runs: &[&L3Out]) -> BTreeMap<[u8; 16], Full> {
    winners(runs)
        .into_iter()
        .filter(|(_, f)| f.kind != CensorKind::Closed)
        .collect()
}

/// `prior.scored` after `runs`: each winner's versions, retractions included.
fn scored_after(runs: &[&L3Out]) -> BTreeMap<[u8; 16], ScoredVersion> {
    winners(runs)
        .into_iter()
        .map(|(id, f)| (id, scored_version(f.obs_version, f.pred_recorded_at)))
        .collect()
}

/// Run 1 scores `rows`; run 2 restates them to `changed` (stamped `NOW + 1`).
fn rescore(preds_: Vec<PredictionBatch>, rows: &[Obs], changed: &[Obs]) -> (L3Out, L3Out) {
    let first = run(
        &prior_with(preds_.clone(), &[]),
        &l1_with(rows),
        &L2Out::default(),
    );
    let prior = Prior {
        observations: obs_at(rows, NOW),
        predictions: preds_,
        scored: scored_after(&[&first]),
        ..Prior::default()
    };
    let l1 = L1Out {
        observations: obs_at(changed, NOW + 1),
        ..L1Out::default()
    };
    let second = run(&prior, &l1, &L2Out::default());
    (first, second)
}

/// `id` is a retraction in `out`, at `observed_at`.
fn assert_retracted(out: &L3Out, id: [u8; 16], observed_at: i64) {
    let s = &out.scores;
    let i = row_of(s, id);
    assert_eq!(s.kind[i], CensorKind::Closed);
    assert!(!s.has_dist[i] && !s.informative[i]);
    assert_eq!(s.obs_observed_at[i], observed_at);
    // No NaN or infinity reaches a stored column, even over a missing (±∞) observation.
    assert!(
        [s.residual[i], s.point[i], s.y_ref[i]]
            .iter()
            .all(|x| x.is_finite())
    );
    assert_eq!(
        (s.z[i], s.pit_u[i], s.log_score[i], s.value_weight[i]),
        (None, None, None, None)
    );
    assert!(s.cover.credit.iter().all(|c| c.is_finite()));
}

#[test]
fn own_observation_restated_to_missing_retracts() {
    let inf = f64::INFINITY;
    let rows = [exact("units", "A", 101, 15.0)];
    let missing = ("units", "A", 101, -inf, inf, CensorKind::Missing);
    let preds_ = vec![preds(&[P::pusher("units", "A", 101)])];
    let (first, second) = rescore(preds_, &rows, &[missing]);
    let (id, zero) = (
        pid("pusher", "units", "A", 101),
        ref_id("ref:zero", "units", "A", 101),
    );
    // A retraction for a changed own key carries the new `observed_at`.
    assert_retracted(&second, id, NOW + 1);
    assert_retracted(&second, zero, NOW + 1);
    assert!(view(&[&first, &second]).is_empty());
}

#[test]
fn undecided_occurrence_retracts_the_prob_row() {
    let row = P {
        producer: "pusher",
        target: "sold",
        entity: "A",
        t: 101,
        levels: &[],
        q: &[],
        point: None,
        prob: Some(0.3),
    };
    let rows = [exact("sold", "A", 101, 1.0)];
    let undecided = ("sold", "A", 101, 0.0, 1.0, CensorKind::Interval);
    let (first, second) = rescore(vec![preds(&[row])], &rows, &[undecided]);
    assert_retracted(&second, pid("pusher", "sold", "A", 101), NOW + 1);
    assert!(view(&[&first, &second]).is_empty());
}

#[test]
fn seasonal_past_restated_to_missing_retracts_the_reference() {
    let inf = f64::INFINITY;
    let rows = [
        exact("units", "A", 101, 15.0),
        exact("units", "A", 103, 20.0),
    ];
    let missing = ("units", "A", 101, -inf, inf, CensorKind::Missing);
    let (first, second) = rescore(vec![], &rows, &[missing]);
    let seasonal = ref_id("ref:seasonal_naive", "units", "A", 103);
    // Its own observation did not change: the retraction ties on it and wins on `scored_at`.
    assert_retracted(&second, seasonal, NOW);
    assert!(
        !second
            .scores
            .prediction
            .contains(&ref_id("ref:zero", "units", "A", 103))
    );
    let shown = view(&[&first, &second]);
    assert!(!shown.contains_key(&seasonal));
    assert!(shown.contains_key(&ref_id("ref:zero", "units", "A", 103)));
}

/// Run 1 scores size A101 (sold occurred); run 2 flips sold to not occurred; run 3 flips it
/// back. Each run's `prior.scored` is the winners so far.
pub(super) fn flip_runs() -> [L3Out; 3] {
    let preds_ = vec![preds(&[P::pusher("size", "A", 101)])];
    let rows = [exact("sold", "A", 101, 1.0), exact("size", "A", 101, 15.0)];
    let first = run(
        &prior_with(preds_.clone(), &[]),
        &l1_with(&rows),
        &L2Out::default(),
    );
    // Run 1's versions, committed as it stamped them.
    let committed = || Prior {
        observations: obs_at(&rows, NOW),
        predictions: preds_.clone(),
        ..Prior::default()
    };
    let mut prior = committed();
    prior.scored = scored_after(&[&first]);
    let flipped = exact("sold", "A", 101, 0.0);
    let l1 = L1Out {
        observations: obs_at(&[flipped], NOW + 1),
        ..L1Out::default()
    };
    let second = run(&prior, &l1, &L2Out::default());

    let mut prior = committed();
    push_obs(&mut prior.observations, flipped, NOW + 1);
    prior.scored = scored_after(&[&first, &second]);
    let l1 = L1Out {
        observations: obs_at(&[exact("sold", "A", 101, 1.0)], NOW + 2),
        ..L1Out::default()
    };
    let third = run(&prior, &l1, &L2Out::default());
    [first, second, third]
}

#[test]
fn occurrence_flip_retracts_then_restores_the_given_score() {
    let [first, second, third] = flip_runs();
    let id = pid("pusher", "size", "A", 101);
    let zero = ref_id("ref:zero", "size", "A", 101);
    row_of(&first.scores, id);
    row_of(&first.scores, zero);
    let s = &second.scores;
    for retracted in [id, zero] {
        let i = row_of(s, retracted);
        assert_eq!(s.kind[i], CensorKind::Closed, "an excluded kind");
        assert!(!s.has_dist[i] && !s.zero_mass[i] && !s.informative[i]);
        assert_eq!((s.z[i], s.pit_u[i], s.log_score[i]), (None, None, None));
        assert_eq!(s.value_weight[i], None);
        assert_eq!(
            s.obs_observed_at[i], NOW,
            "ties the old score, so the later write wins"
        );
        assert!(!second.levels.prediction.contains(&retracted));
    }
    let shown = view(&[&first, &second]);
    assert!(
        !shown.contains_key(&id) && !shown.contains_key(&zero),
        "retracted"
    );

    let i = row_of(&third.scores, id);
    assert!(third.scores.has_dist[i]);
    assert_eq!(third.scores.kind[i], CensorKind::Exact);
    let shown = view(&[&first, &second, &third]);
    assert!(
        shown.contains_key(&id) && shown.contains_key(&zero),
        "restored"
    );
}

/// (target, entity, t, value, the version code in each of three runs; 0 = not re-fetched).
type Draw = (usize, usize, i64, u8, [u8; 3]);

const TARGETS: [&str; 3] = ["units", "sold", "size"];
const ENTITIES: [&str; 2] = ["A", "B"];

/// Version `code` of a draw's key: quantities as exact, right, unsettled, missing, closed or
/// interval; `sold` as not occurred, occurred, undecided, missing or closed.
fn version(d: &Draw, code: u8) -> Obs {
    let (target, entity, t) = (TARGETS[d.0], ENTITIES[d.1], d.2);
    let (y, inf) = (f64::from(d.3), f64::INFINITY);
    let kind_of = |lo: f64, hi: f64, k| (target, entity, t, lo, hi, k);
    match (target == "sold", code) {
        (_, 5) => kind_of(-inf, inf, CensorKind::Missing),
        (_, 6) => kind_of(-inf, inf, CensorKind::Closed),
        (true, 1) => kind_of(0.0, 0.0, CensorKind::Exact),
        (true, 2) => kind_of(1.0, 1.0, CensorKind::Exact),
        (true, 3) => kind_of(0.0, 1.0, CensorKind::Interval),
        (true, _) => kind_of(0.5, 1.0, CensorKind::Interval),
        (false, 1) => kind_of(y, y, CensorKind::Exact),
        (false, 2) => kind_of(y + 3.0, y + 3.0, CensorKind::Exact),
        (false, 3) => kind_of(y, inf, CensorKind::Right),
        (false, 4) => kind_of(y, inf, CensorKind::Unsettled),
        (false, _) => kind_of(y, y + 2.0, CensorKind::Interval),
    }
}

fn every_prediction() -> Vec<PredictionBatch> {
    let (mut quantiles, mut probs) = (Vec::new(), Vec::new());
    for e in ENTITIES {
        for t in 100..=105 {
            quantiles.push(P::pusher("units", e, t));
            quantiles.push(P::pusher("size", e, t));
            probs.push(P {
                producer: "pusher",
                target: "sold",
                entity: e,
                t,
                levels: &[],
                q: &[],
                point: None,
                prob: Some(0.3),
            });
        }
    }
    vec![preds(&quantiles), preds(&probs)]
}

/// What L1 emits per run (a version equal to the key's last one is unchanged and dropped), and
/// the final version of every key, each stamped with its run's `observed_at`.
fn schedule(draws: &[Draw]) -> ([Vec<(Obs, i64)>; 3], Vec<(Obs, i64)>) {
    let mut runs: [Vec<(Obs, i64)>; 3] = Default::default();
    let mut last = Vec::new();
    for (k, d) in draws.iter().enumerate() {
        let mut current: Option<(Obs, i64)> = None;
        for (r, &code) in d.4.iter().enumerate() {
            if code == 0 {
                continue;
            }
            let o = version(d, code);
            let same = current.is_some_and(|(c, _)| {
                (c.3.to_bits(), c.4.to_bits(), c.5) == (o.3.to_bits(), o.4.to_bits(), o.5)
            });
            if !same {
                let at = (r as i64 + 1) * 10_000 + k as i64;
                runs[r].push((o, at));
                current = Some((o, at));
            }
        }
        last.extend(current);
    }
    (runs, last)
}

fn observations(rows: &[(Obs, i64)]) -> ObservationBatch {
    let mut b = ObservationBatch::default();
    for &(o, at) in rows {
        push_obs(&mut b, o, at);
    }
    b
}

proptest! {
    /// Three runs whose keys overlap: restatements hit `t − season` and the occurrence keys,
    /// flip occurrence both ways, turn rows missing, closed or undecided and back (a restore
    /// after a retraction). Each run's `prior.scored` is the winners so far, retractions
    /// included. The reader's view of the three equals one run over the final versions, row for
    /// row. Past values before `from` (which L1 never re-reads) are committed first.
    #[test]
    fn overlapping_restatements_equal_full_rescore(
        draws in prop::collection::vec(
            (0usize..3, 0usize..2, 100i64..=105, 0u8..30, prop::array::uniform3(0u8..8)),
            0..24,
        ),
        past in prop::collection::vec((0usize..2, 98i64..100, 0u8..30), 0..4),
    ) {
        let mut seen = BTreeSet::new();
        let draws: Vec<Draw> = draws.into_iter().filter(|d| seen.insert((d.0, d.1, d.2))).collect();
        let mut committed = ObservationBatch::default();
        let mut seen_past = BTreeSet::new();
        for &(e, t, v) in past.iter().filter(|p| seen_past.insert((p.0, p.1))) {
            let y = f64::from(v);
            push_obs(&mut committed, ("units", ENTITIES[e], t, y, y, CensorKind::Exact), 1);
        }
        let (runs, last) = schedule(&draws);
        let mut outs: Vec<L3Out> = Vec::new();
        let mut seen_rows: Vec<(Obs, i64)> = Vec::new();
        for emitted in &runs {
            let mut prior = Prior {
                observations: committed.clone(),
                predictions: every_prediction(),
                scored: scored_after(&outs.iter().collect::<Vec<_>>()),
                ..Prior::default()
            };
            for &(o, at) in &seen_rows {
                push_obs(&mut prior.observations, o, at);
            }
            let l1 = L1Out { observations: observations(emitted), ..L1Out::default() };
            let out = run(&prior, &l1, &L2Out::default());
            by_id(full_rows(&out)); // one row per id per run: a score and its retraction never both
            outs.push(out);
            seen_rows.extend(emitted.iter().copied());
        }
        let full = run(
            &Prior { observations: committed, predictions: every_prediction(), ..Prior::default() },
            &L1Out { observations: observations(&last), ..L1Out::default() },
            &L2Out::default(),
        );
        prop_assert_eq!(view(&outs.iter().collect::<Vec<_>>()), view(&[&full]));
    }
}

/// A changed re-send is a new version under the same id (design §11.1): a newer
/// `recorded_at` re-scores, and so does the pull's version even when its `recorded_at` ties
/// the scored one (a frozen clock), since the pull appends only changed rows.
#[test]
fn new_prediction_version_rescores() {
    let id = pid("pusher", "units", "A", 102);
    let committed = preds(&[P::pusher("units", "A", 102)]);
    let rows = [exact("units", "A", 102, 30.0)];
    let mut prior = prior_with(vec![committed.clone()], &rows);
    let was = obs_version(30.0, 30.0, CensorKind::Exact);
    prior.scored.insert(id, scored_version(was, issued(102)));
    let pusher_ids = |out: &L3Out| -> Vec<[u8; 16]> {
        let s = &out.scores;
        rows_of(s, "pusher")
            .iter()
            .map(|&i| s.prediction[i])
            .collect()
    };
    let unchanged = run(&prior, &L1Out::default(), &L2Out::default());
    assert!(
        pusher_ids(&unchanged).is_empty(),
        "the scored version is current"
    );

    let mut newer = committed.clone();
    newer.recorded_at[0] += 1;
    newer.q = vec![12.0, 22.0, 44.0];
    let mut later = prior.clone();
    later.predictions = vec![newer];
    let out = run(&later, &L1Out::default(), &L2Out::default());
    assert_eq!(pusher_ids(&out), vec![id], "a newer recorded_at");
    let i = row_of(&out.scores, id);
    assert_eq!(out.scores.pred_recorded_at[i], issued(102) + 1);

    let mut pulled = committed;
    pulled.q = vec![12.0, 22.0, 44.0];
    let l2 = L2Out {
        predictions: vec![pulled],
        ..L2Out::default()
    };
    let out = run(&prior, &L1Out::default(), &l2);
    assert_eq!(pusher_ids(&out), vec![id], "the pull's tied version");
    assert!(close(out.scores.point[row_of(&out.scores, id)], 22.0));
}

mod written_at;
