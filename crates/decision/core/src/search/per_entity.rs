//! Per-entity search (design §1): one value per entity for the `per_entity` parameters.
//!
//! Entities step independently and every metric sums over entities, so a scenario's
//! metric total is the sum of each entity's contribution, and an entity's contribution
//! depends only on its own values. The run simulates each entity under each of its own
//! levels once ([`Contributions`]) and this module chooses the combination by arithmetic:
//! the joint space is `levels^entities`, the work `entities × levels`.
//!
//! That additivity is an assumption a coded policy can break (a budget shared across
//! entities), so every score here is a prediction. The run simulates the chosen vector
//! whole and reports that, with the gap to the prediction (DE-19).
//!
//! **Coordinate ascent** from live: for each entity in turn, the level that most improves
//! the joint goal with every other entity fixed, until a pass changes nothing (at most
//! [`MAX_PASSES`]). Each move must be strictly better by [`rank`], so it never ends worse
//! than live. For a `mean`-type goal with no constraint the problem is separable and one
//! pass reaches the optimum; for a quantile goal or a constraint over totals it is a local
//! optimum.
//!
//! **Cost** (DE-22): contributions are kept as numbers, only the metrics the goal reads, and
//! every level is scored through one scratch [`Totals`] overwritten in place, so a pass
//! copies no map and no metric name.

use crate::goal::{Goal, Score, rank};
use crate::metrics::Totals;

/// The most passes over the entities before the ascent stops where it is.
pub const MAX_PASSES: usize = 20;

/// Each entity's contribution under each of its levels, packed: one number per scenario and
/// metric the goal reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Contributions {
    /// Every scenario with every metric the goal reads, at 0: what the packed numbers
    /// stand for, in this map's own order.
    blank: Totals,
    /// `[entity][level]`: that entity's numbers with its values at that level. An entity
    /// may have fewer levels than another.
    per_entity: Vec<Vec<Vec<f64>>>,
    /// Each entity's live level: where the ascent starts.
    live: Vec<usize>,
}

impl Contributions {
    /// No levels yet, for one entity per `live` level, scored by `goal` on `scenarios`.
    pub fn new(goal: &Goal, scenarios: &[u32], live: Vec<usize>) -> Self {
        let reads = goal.reads();
        let zeros = || reads.iter().map(|m| (m.to_string(), 0.0)).collect();
        Self {
            blank: scenarios.iter().map(|&s| (s, zeros())).collect(),
            per_entity: vec![vec![]; live.len()],
            live,
        }
    }

    /// `entity`'s next level: its totals over the run's scenarios, of which only what the
    /// goal reads is kept. The step loop totals every metric on every scenario, so a
    /// missing one is a caller bug; it counts as 0.
    pub fn push(&mut self, entity: usize, totals: &Totals) {
        let mut packed = Vec::with_capacity(self.cells());
        for (scenario, metrics) in &self.blank {
            let from = totals.get(scenario);
            for metric in metrics.keys() {
                let v = from.and_then(|m| m.get(metric)).copied();
                debug_assert!(v.is_some(), "no `{metric}` on scenario {scenario}");
                packed.push(v.unwrap_or(0.0));
            }
        }
        self.per_entity[entity].push(packed);
    }

    /// The numbers in one level.
    fn cells(&self) -> usize {
        self.blank.values().map(|metrics| metrics.len()).sum()
    }
}

/// Where the ascent ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Ascent {
    /// Each entity's chosen level.
    pub choice: Vec<usize>,
    /// The score of `choice`'s joint totals.
    pub score: Score,
    /// Passes run, the last changing nothing unless `converged` is false.
    pub passes: usize,
    pub converged: bool,
}

/// Coordinate ascent from `c.live` on `goal`.
pub fn ascend(c: &Contributions, goal: &Goal) -> Ascent {
    ascend_within(c, goal, MAX_PASSES)
}

fn ascend_within(c: &Contributions, goal: &Goal, max_passes: usize) -> Ascent {
    let mut at = Position {
        c,
        goal,
        choice: c.live.clone(),
        totals: vec![0.0; c.cells()],
        scratch: c.blank.clone(),
    };
    let mut passes = 0;
    let mut converged = false;
    while passes < max_passes && !converged {
        passes += 1;
        converged = !at.pass();
    }
    // Rebuilt even so: a last pass that moved leaves running totals with its own rounding.
    let score = at.rebuild();
    Ascent {
        choice: at.choice,
        score,
        passes,
        converged,
    }
}

/// Where the ascent stands.
struct Position<'a> {
    c: &'a Contributions,
    goal: &'a Goal,
    choice: Vec<usize>,
    /// The joint totals of `choice`, packed as the contributions are.
    totals: Vec<f64>,
    /// What the goal reads: every score overwrites its values.
    scratch: Totals,
}

impl Position<'_> {
    /// One pass over the entities; whether any moved.
    fn pass(&mut self) -> bool {
        // Fresh each pass, so the running sums' rounding never accumulates.
        let mut score = self.rebuild();
        let mut changed = false;
        for e in 0..self.choice.len() {
            if let Some((k, s)) = self.best_move(e, &score) {
                self.accept(e, k);
                score = s;
                changed = true;
            }
        }
        changed
    }

    /// Sum `choice`'s contributions from 0, in entity order, and score them.
    fn rebuild(&mut self) -> Score {
        self.totals.fill(0.0);
        for (levels, &k) in self.c.per_entity.iter().zip(&self.choice) {
            for (t, v) in self.totals.iter_mut().zip(&levels[k]) {
                *t += v;
            }
        }
        overwrite(&mut self.scratch, self.totals.iter().copied());
        self.goal.score(&self.scratch)
    }

    /// Entity `e`'s best level other than its current one, with every other entity fixed,
    /// when it is strictly ahead of `score`.
    fn best_move(&mut self, e: usize, score: &Score) -> Option<(usize, Score)> {
        let (levels, current) = (&self.c.per_entity[e], self.choice[e]);
        let mut best: Option<(usize, Score)> = None;
        for (k, level) in levels.iter().enumerate().filter(|(k, _)| *k != current) {
            let cells = self.totals.iter().zip(&levels[current]).zip(level);
            let moved = cells.map(|((&t, &old), &new)| swapped(t, old, new));
            overwrite(&mut self.scratch, moved);
            let s = self.goal.score(&self.scratch);
            if better(&s, best.as_ref().map_or(score, |(_, b)| b)) {
                best = Some((k, s));
            }
        }
        best
    }

    /// Move entity `e` to level `k`.
    fn accept(&mut self, e: usize, k: usize) {
        let levels = &self.c.per_entity[e];
        let cells = levels[self.choice[e]].iter().zip(&levels[k]);
        for (t, (&old, &new)) in self.totals.iter_mut().zip(cells) {
            *t = swapped(*t, old, new);
        }
        self.choice[e] = k;
    }
}

/// A joint total with one entity's contribution replaced. Scoring a move and taking it
/// must round the same way, so both go through here.
fn swapped(total: f64, old: f64, new: f64) -> f64 {
    total - old + new
}

/// Every value of `into`, in order, from `values`.
fn overwrite(into: &mut Totals, values: impl Iterator<Item = f64>) {
    let cells = into.values_mut().flat_map(|metrics| metrics.values_mut());
    for (cell, v) in cells.zip(values) {
        *cell = v;
    }
}

/// `a` strictly ahead of `b` by [`rank`] (a tie keeps `b`).
fn better(a: &Score, b: &Score) -> bool {
    rank(&[b.clone(), a.clone()])[0] == 1
}

#[cfg(test)]
#[path = "per_entity_tests.rs"]
mod tests;
