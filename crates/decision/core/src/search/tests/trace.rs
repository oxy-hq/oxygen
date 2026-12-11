//! The trace replays a finished search's records and writes down the rounds it walked.

use super::*;

fn halving() -> (Search, Search, Candidate) {
    let (space, baseline) = wide_space();
    let make = || {
        Search::new(
            &space,
            baseline.clone(),
            &spec(64, SearchMethod::Auto),
            Draws {
                scenarios: 500,
                seed: 42,
            },
            goal("mean(m)", &[]),
        )
    };
    (make(), make(), baseline)
}

fn replay(mut search: Search, records: &[(usize, Totals)]) -> SearchTrace {
    for (id, t) in records {
        search.record(*id, t.clone());
    }
    search.trace(false)
}

#[test]
fn search_trace_walks_the_halving_rounds_the_search_walked() {
    let (live, fresh, _) = halving();
    let run = drive(live, &|c, s| sum(c) + noise(c, s, 1.0, 0.1));
    let trace = replay(fresh, &run.records);
    assert!(trace.finished);
    let sizes: Vec<(usize, u32)> = (trace.rounds.iter())
        .map(|r| (r.entries.len(), r.scenarios))
        .collect();
    assert_eq!(
        sizes[0],
        (64, 20),
        "every drawn candidate on the first prefix"
    );
    for pair in trace.rounds.windows(2) {
        let kept: BTreeSet<usize> = (pair[0].entries.iter())
            .filter(|e| e.kept)
            .map(|e| e.id)
            .collect();
        let next: BTreeSet<usize> = pair[1].entries.iter().map(|e| e.id).collect();
        assert_eq!(kept, next, "who a round keeps is who the next one ranks");
        assert!(pair[1].scenarios > pair[0].scenarios || pair[1].scenarios == 500);
    }
    let last = trace.rounds.last().unwrap();
    assert_eq!(last.scenarios, 500);
    let picked: Vec<usize> = (last.entries.iter())
        .filter(|e| e.kept)
        .map(|e| e.id)
        .collect();
    assert_eq!(
        picked, run.result.top_k,
        "the last round's keep is the search's top, in order"
    );
    assert!(
        trace
            .rounds
            .iter()
            .all(|r| r.entries.iter().any(|e| e.id == 0)),
        "the baseline rides every round"
    );
    assert!(trace.candidates.contains_key(&0));
}

#[test]
fn search_trace_of_a_stopped_search_ends_on_an_incomplete_round() {
    let (live, fresh, _) = halving();
    let run = drive(live, &|c, s| sum(c) + noise(c, s, 1.0, 0.1));
    // Stop part way into the second round: its first few candidates were scored.
    let first_round = run.batches[0].0;
    let trace = replay(fresh, &run.records[..first_round + 3]);
    assert!(!trace.finished);
    assert_eq!(trace.rounds.len(), 2);
    assert!(trace.rounds[0].complete);
    let open = &trace.rounds[1];
    assert!(!open.complete);
    let survivors = (trace.rounds[0].entries.iter()).filter(|e| e.kept).count();
    assert_eq!(open.entries.len(), survivors, "every survivor is listed");
    let done = (open.entries.iter())
        .filter(|e| e.scenarios_scored == open.scenarios as usize)
        .count();
    assert_eq!(
        done, 3,
        "three were scored on the whole prefix, the rest on the last one"
    );
    assert!(open.entries.iter().all(|e| !e.kept));
}

#[test]
fn search_trace_of_a_grid_is_one_round() {
    let baseline = fbm_space(&Candidate::new()).defaults();
    let space = fbm_space(&baseline);
    let make = || {
        Search::new(
            &space,
            baseline.clone(),
            &spec(200, SearchMethod::Auto),
            Draws {
                scenarios: 30,
                seed: 42,
            },
            goal("mean(m)", &[]),
        )
    };
    let run = drive(make(), &|c, s| sum(c) + noise(c, s, 1.0, 0.0));
    let trace = replay(make(), &run.records);
    assert_eq!(trace.rounds.len(), 1);
    assert_eq!(trace.rounds[0].entries.len(), 154);
    let picked: Vec<usize> = (trace.rounds[0].entries.iter())
        .filter(|e| e.kept)
        .map(|e| e.id)
        .collect();
    assert_eq!(picked, run.result.top_k);
}
