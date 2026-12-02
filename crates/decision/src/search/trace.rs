//! How a search reached its pick, rebuilt from the totals it recorded.
//!
//! A search is a pure function of its spec, its baseline and the totals recorded into it
//! (see the module docs), so replaying a run's stored totals into a fresh [`Search`] walks
//! the same rounds it walked, and [`Search::trace`] writes each one down: the scenario
//! prefix it ranked on, every survivor's score on that prefix, and who went on. Nothing is
//! simulated again.

use std::collections::BTreeMap;

use super::{BASELINE, Candidate, Draws, ParameterSpace, Search, Totals, shared_held};
use crate::DecisionError;
use crate::goal::{Goal, Score, rank};
use crate::hooks::{BatchTotals, FLOOR_HITS_PREFIX};
use crate::spec::DecisionSpec;

/// One survivor of a round: its score on the round's scenario prefix.
#[derive(Clone, Debug, PartialEq)]
pub struct TraceEntry {
    pub id: usize,
    /// The goal on the scenarios of `0..scenarios` this candidate has. In a finished round
    /// that is all of them; in the round a stopped run was in, maybe fewer.
    pub score: Score,
    pub scenarios_scored: usize,
    /// It went on to the next round, or, in the last round, it is one of the top.
    pub kept: bool,
}

/// One round: the survivors ranked on scenarios `0..scenarios`, best first.
#[derive(Clone, Debug, PartialEq)]
pub struct TraceRound {
    pub scenarios: u32,
    pub entries: Vec<TraceEntry>,
    /// Every survivor was scored on the whole prefix. `false` only for the last round of a
    /// run stopped mid-round (wall time, a cancel, a failure, or still running).
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchTrace {
    /// A grid scores every candidate on every scenario in one round.
    pub grid: bool,
    /// The search's `S`.
    pub scenarios: u32,
    pub top_k: usize,
    /// Every candidate a round lists, by id. Id 0 is the baseline.
    pub candidates: BTreeMap<usize, Candidate>,
    pub rounds: Vec<TraceRound>,
    /// The search reached its end; `false` when a round is still missing totals.
    pub finished: bool,
}

/// The search `spec` ran with `baseline` as the live parameters, replayed over `totals`
/// (a run's stored per-candidate, per-scenario totals). Totals for an id the search never
/// drew, or a scenario past `S`, are not the search's and are left out.
pub fn search_trace(
    spec: &DecisionSpec,
    baseline: &Candidate,
    totals: BatchTotals,
) -> Result<SearchTrace, DecisionError> {
    let names: Vec<String> = spec.metrics.keys().cloned().collect();
    let goal = Goal::compile(&spec.goal, &spec.constraints, &names)?;
    let space = ParameterSpace::with_held(&spec.parameters, &shared_held(spec), baseline);
    let mut full = space.defaults();
    full.extend(baseline.iter().map(|(k, v)| (k.clone(), *v)));
    let mut search = Search::new(
        &space,
        full,
        &spec.search,
        Draws {
            scenarios: spec.scenarios,
            seed: spec.seed,
        },
        goal,
    );
    let grid = search.prefix >= search.scenarios;
    for (id, per) in totals {
        if id >= search.candidates.len() {
            continue;
        }
        let kept: Totals = per
            .into_iter()
            .filter(|(s, _)| *s < search.scenarios)
            .filter(|(s, _)| !search.totals[id].contains_key(s))
            // A batch's floor counts ride its saved totals; they are not metrics.
            .map(|(s, m)| {
                (
                    s,
                    m.into_iter()
                        .filter(|(k, _)| !k.starts_with(FLOOR_HITS_PREFIX))
                        .collect(),
                )
            })
            .collect();
        search.record(id, kept);
    }
    Ok(search.trace(grid))
}

impl Search {
    /// Walk the recorded rounds as [`Search::next_batch`] would, writing each down.
    pub(super) fn trace(mut self, grid: bool) -> SearchTrace {
        let mut rounds = Vec::new();
        let mut finished = true;
        while !self.done {
            if self.missing().is_some() {
                rounds.push(self.round(|_| false, false));
                finished = false;
                break;
            }
            if self.prefix >= self.scenarios {
                let top = self.top();
                rounds.push(self.round(|id| top.contains(&id), true));
                self.done = true;
            } else if self.survivors.len() <= self.top_k {
                rounds.push(self.round(|_| true, true));
                self.prefix = self.scenarios;
            } else {
                let next = self.cut();
                rounds.push(self.round(|id| next.contains(&id), true));
                self.survivors = next;
                self.prefix = self.prefix.saturating_mul(2).min(self.scenarios);
            }
        }
        let candidates = (rounds.iter())
            .flat_map(|r| r.entries.iter().map(|e| e.id))
            .chain([BASELINE])
            .map(|id| (id, self.candidates[id].clone()))
            .collect();
        SearchTrace {
            grid,
            scenarios: self.scenarios,
            top_k: self.top_k,
            candidates,
            rounds,
            finished,
        }
    }

    /// The survivors on this round's prefix, best first.
    fn round(&self, kept: impl Fn(usize) -> bool, complete: bool) -> TraceRound {
        let scored: Vec<(usize, Totals)> = (self.survivors.iter())
            .map(|&id| (id, self.on_prefix(id)))
            .filter(|(_, t)| !t.is_empty())
            .collect();
        let scores: Vec<Score> = scored.iter().map(|(_, t)| self.goal.score(t)).collect();
        let entries = rank(&scores)
            .into_iter()
            .map(|i| TraceEntry {
                id: scored[i].0,
                score: scores[i].clone(),
                scenarios_scored: scored[i].1.len(),
                kept: kept(scored[i].0),
            })
            .collect();
        TraceRound {
            scenarios: self.prefix,
            entries,
            complete,
        }
    }

    /// The final round's pick, as [`Search::finish`] makes it: up to `top_k` feasible
    /// survivors with every scenario, best first.
    fn top(&self) -> Vec<usize> {
        let full: Vec<usize> = (self.survivors.iter().copied())
            .filter(|&id| self.totals[id].len() == self.scenarios as usize)
            .collect();
        let scores: Vec<Score> = (full.iter())
            .map(|&id| self.goal.score(&self.totals[id]))
            .collect();
        rank(&scores)
            .into_iter()
            .filter(|&i| scores[i].feasible)
            .take(self.top_k)
            .map(|i| full[i])
            .collect()
    }
}
