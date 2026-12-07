//! Parameter search: a grid when the space is small, successive halving otherwise.
//!
//! Every candidate is scored on the same scenario ids `0..S` (common random numbers),
//! so scenario `k` is the same world for each of them. The search is a state machine:
//! [`Search::next_batch`] says what to simulate, [`Search::record`] takes the totals
//! back. The caller records every candidate of a batch before asking for the next one;
//! asked early, `next_batch` re-issues whatever is still unrecorded rather than moving
//! on. Which round the search is in, and who survives it, is recomputed from the
//! recorded totals alone (ranking each round on its own scenario prefix), so a search
//! resumed by replaying its `record` calls into a fresh `Search` reaches the same state
//! and recomputes nothing.
//!
//! **Halving** (η = 2): `n0 = min(budget, size)` distinct candidates drawn from
//! `search_stream(seed)`, the baseline among them; with `R = ceil(log2 n0)`, round `r`
//! scores the survivors on scenarios `0..s_r`, `s_0 = max(ceil(S / 2^R), min(S, 20))`,
//! doubling up to `S`. After each round the top `ceil((n - 1) / 2)` of the `n - 1`
//! non-baseline survivors by [`rank`] survive, plus the baseline. The search ends once at most `top_k` survive with all
//! `S` scenarios; when they number `top_k` or fewer but lack scenarios, one more round
//! completes them. It also ends when the prefix reaches `S` with more than `top_k`
//! left: no survivor could be scored further, and `top_k` takes the best of them.
//! **Grid**: every candidate on
//! all `S` scenarios in one batch. **Auto**: grid when `size ≤ budget`, else halving.
//! An explicit `grid` enumerates the whole product whatever the budget.

use std::collections::BTreeMap;

use crate::goal::{Goal, Score, rank};
use crate::seed::search_stream;
use crate::spec::{SearchMethod, SearchSpec};

pub mod per_entity;
mod space;
mod trace;

pub use space::{DEFAULT_LEVELS, MAX_LEVELS, ParameterSpace, searched_per_entity, shared_held};
pub use trace::{SearchTrace, TraceEntry, TraceRound, search_trace};

/// Parameter values by name: number and int as is, bool 0/1, enum the index into
/// `values`.
pub type Candidate = BTreeMap<String, f64>;

type Totals = BTreeMap<u32, BTreeMap<String, f64>>;

/// Halving's first round uses at least this many scenarios (or all, when fewer).
const MIN_FIRST_ROUND: u32 = 20;

/// Simulate these candidates on these scenarios, then `record` each.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkBatch {
    pub candidates: Vec<usize>,
    /// Ascending; only scenarios none of `candidates` has been scored on.
    pub scenarios: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchResult {
    pub baseline: usize,
    /// Every candidate scored at least once. Those with all `S` scenarios come first,
    /// ordered by [`rank`]; then the rest by scenarios scored (most first), ties by
    /// [`rank`]. Infeasible candidates stay, with their violations.
    pub evaluated: Vec<Evaluated>,
    /// Up to `top_k` feasible candidates with all `S` scenarios, best first.
    pub top_k: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Evaluated {
    pub id: usize,
    pub candidate: Candidate,
    pub scenarios_scored: usize,
    /// The goal on every scenario this candidate was scored on.
    pub score: Score,
    pub per_scenario: Totals,
}

/// The search state. Candidate ids index `candidates`; the baseline is id 0.
pub struct Search {
    goal: Goal,
    scenarios: u32,
    top_k: usize,
    candidates: Vec<Candidate>,
    totals: Vec<Totals>,
    /// Ascending ids still in the race.
    survivors: Vec<usize>,
    /// The current round scores survivors on scenarios `0..prefix`.
    prefix: u32,
    done: bool,
}

const BASELINE: usize = 0;

/// The scenarios a search scores on and the seed its sample of the space is drawn from.
#[derive(Clone, Copy, Debug)]
pub struct Draws {
    pub scenarios: u32,
    pub seed: u64,
}

impl Search {
    pub fn new(
        space: &ParameterSpace,
        baseline: Candidate,
        spec: &SearchSpec,
        Draws { scenarios, seed }: Draws,
        goal: Goal,
    ) -> Self {
        let baseline = space.complete(&baseline);
        let grid = match spec.method {
            SearchMethod::Grid => true,
            SearchMethod::Halving => false,
            SearchMethod::Auto => space.size() <= spec.budget as u128,
        };
        let others = if grid {
            let base = space::key(&baseline);
            space
                .all()
                .into_iter()
                .filter(|c| space::key(c) != base)
                .collect()
        } else {
            let n0 = (spec.budget as u128).min(space.size()).max(1) as usize;
            let mut rng = search_stream(seed);
            space.sample_excluding(n0 - 1, &mut rng, std::slice::from_ref(&baseline))
        };
        let mut candidates = vec![baseline];
        candidates.extend(others);
        let prefix = if grid {
            scenarios
        } else {
            first_prefix(candidates.len(), scenarios)
        };
        Self {
            goal,
            scenarios,
            top_k: spec.top_k,
            totals: vec![Totals::new(); candidates.len()],
            survivors: (0..candidates.len()).collect(),
            candidates,
            prefix,
            done: false,
        }
    }

    pub fn candidate(&self, id: usize) -> &Candidate {
        &self.candidates[id]
    }

    /// The next work, or `None` when the search is done.
    pub fn next_batch(&mut self) -> Option<WorkBatch> {
        while !self.done {
            if let Some(batch) = self.missing() {
                return Some(batch);
            }
            self.advance();
        }
        None
    }

    /// Merge one candidate's per-scenario totals. A scenario it already has is kept as
    /// first recorded (never counted twice) and one outside `0..S` is dropped; both are
    /// caller bugs, asserted in debug builds.
    pub fn record(&mut self, id: usize, totals: Totals) {
        let mine = &mut self.totals[id];
        for (s, m) in totals {
            debug_assert!(
                s < self.scenarios,
                "scenario {s} out of 0..{}",
                self.scenarios
            );
            debug_assert!(!mine.contains_key(&s), "candidate {id} re-scored on {s}");
            if s < self.scenarios {
                mine.entry(s).or_insert(m);
            }
        }
    }

    pub fn finish(self) -> SearchResult {
        let s_all = self.scenarios as usize;
        let evaluated: Vec<Evaluated> = (0..self.candidates.len())
            .filter(|&id| !self.totals[id].is_empty())
            .map(|id| Evaluated {
                id,
                candidate: self.candidates[id].clone(),
                scenarios_scored: self.totals[id].len(),
                score: self.goal.score(&self.totals[id]),
                per_scenario: self.totals[id].clone(),
            })
            .collect();
        let scores: Vec<Score> = evaluated.iter().map(|e| e.score.clone()).collect();
        let mut position = vec![0; scores.len()];
        for (pos, i) in rank(&scores).into_iter().enumerate() {
            position[i] = pos;
        }
        let mut keyed: Vec<(usize, Evaluated)> = position.into_iter().zip(evaluated).collect();
        keyed.sort_by_key(|(pos, e)| {
            let n = e.scenarios_scored;
            (n < s_all, std::cmp::Reverse(n), *pos)
        });
        let evaluated: Vec<Evaluated> = keyed.into_iter().map(|(_, e)| e).collect();
        let top_k = evaluated
            .iter()
            .filter(|e| e.scenarios_scored == s_all && e.score.feasible)
            .take(self.top_k)
            .map(|e| e.id)
            .collect();
        SearchResult {
            baseline: BASELINE,
            evaluated,
            top_k,
        }
    }

    /// The survivors still lacking part of this round's prefix: those needing exactly
    /// what the first of them needs (in a round they share it; a partial replay may not).
    fn missing(&self) -> Option<WorkBatch> {
        let needs = |id: usize| -> Vec<u32> {
            (0..self.prefix)
                .filter(|s| !self.totals[id].contains_key(s))
                .collect()
        };
        let mut wanted = None;
        let mut candidates = vec![];
        for &id in &self.survivors {
            let need = needs(id);
            if need.is_empty() {
                continue;
            }
            match &wanted {
                None => {
                    wanted = Some(need);
                    candidates.push(id);
                }
                Some(w) if *w == need => candidates.push(id),
                Some(_) => {}
            }
        }
        wanted.map(|scenarios| WorkBatch {
            candidates,
            scenarios,
        })
    }

    /// The round is complete: stop, complete the last few, or cut and widen the prefix.
    /// Once the prefix is all `S` scenarios no survivor can need more, so further cuts
    /// would change nothing a caller sees: the search is done.
    fn advance(&mut self) {
        if self.prefix >= self.scenarios {
            self.done = true;
        } else if self.survivors.len() <= self.top_k {
            self.prefix = self.scenarios;
        } else {
            self.survivors = self.cut();
            self.prefix = self.prefix.saturating_mul(2).min(self.scenarios);
        }
    }

    /// The top half of the other survivors on this round's prefix, plus the baseline: it
    /// is kept whatever its rank, so it is not ranked against them. Ranking it among them
    /// and re-adding it when cut kept `ceil(n / 2) + 1`, which is `n` at three survivors:
    /// the cut stopped shrinking there (DE-10).
    fn cut(&self) -> Vec<usize> {
        let others: Vec<usize> = (self.survivors.iter().copied())
            .filter(|&id| id != BASELINE)
            .collect();
        let scores: Vec<Score> = (others.iter())
            .map(|&id| self.goal.score(&self.on_prefix(id)))
            .collect();
        let mut kept: Vec<usize> = (rank(&scores).into_iter())
            .take(others.len().div_ceil(2))
            .map(|i| others[i])
            .collect();
        kept.push(BASELINE);
        kept.sort_unstable();
        kept
    }

    /// A candidate's totals on scenarios `0..prefix` only, so a replay holding later
    /// rounds' totals ranks this round as it was first ranked.
    fn on_prefix(&self, id: usize) -> Totals {
        self.totals[id]
            .range(..self.prefix)
            .map(|(s, m)| (*s, m.clone()))
            .collect()
    }
}

/// `s_0 = max(ceil(S / 2^R), min(S, 20))` with `R = ceil(log2 n0)`.
fn first_prefix(n0: usize, scenarios: u32) -> u32 {
    let rounds = (n0.max(1) as u128).next_power_of_two().trailing_zeros();
    let shrunk = (scenarios as u128).div_ceil(1u128 << rounds) as u32;
    shrunk.max(scenarios.min(MIN_FIRST_ROUND))
}

#[cfg(test)]
mod tests;
