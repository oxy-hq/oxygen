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
//! optimum, which [`Ascent::separable`] says the caller cannot rule out.

use std::collections::BTreeMap;

use crate::goal::{Goal, Score, rank};

/// Scenario id → metric → total.
pub type Totals = BTreeMap<u32, BTreeMap<String, f64>>;

/// The most passes over the entities before the ascent stops where it is.
pub const MAX_PASSES: usize = 20;

/// Each entity's contribution under each of its levels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contributions {
    /// `[entity][level]`: that entity's totals with its values at that level. An entity
    /// may have fewer levels than another.
    pub per_entity: Vec<Vec<Totals>>,
    /// Each entity's live level: where the ascent starts.
    pub live: Vec<usize>,
}

/// Where the ascent ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Ascent {
    /// Each entity's chosen level.
    pub choice: Vec<usize>,
    /// The joint totals of `choice`, and its score.
    pub totals: Totals,
    pub score: Score,
    /// Passes run, the last changing nothing unless `converged` is false.
    pub passes: usize,
    pub converged: bool,
}

/// The joint totals of one level per entity.
pub fn joint(c: &Contributions, choice: &[usize]) -> Totals {
    let mut t = Totals::new();
    for (e, &k) in choice.iter().enumerate() {
        add(&mut t, &c.per_entity[e][k], 1.0);
    }
    t
}

/// Coordinate ascent from `c.live` on `goal`.
pub fn ascend(c: &Contributions, goal: &Goal) -> Ascent {
    let mut choice = c.live.clone();
    let mut passes = 0;
    let mut converged = false;
    while passes < MAX_PASSES {
        passes += 1;
        // Fresh each pass, so the running sums' rounding never accumulates.
        let mut totals = joint(c, &choice);
        let mut score = goal.score(&totals);
        let mut changed = false;
        for (e, levels) in c.per_entity.iter().enumerate() {
            let current = choice[e];
            let mut best = None;
            for (k, contribution) in levels.iter().enumerate().filter(|(k, _)| *k != current) {
                let mut moved = totals.clone();
                add(&mut moved, &levels[current], -1.0);
                add(&mut moved, contribution, 1.0);
                let s = goal.score(&moved);
                let incumbent = best
                    .as_ref()
                    .map_or(&score, |(_, b, _): &(usize, Score, Totals)| b);
                if better(&s, incumbent) {
                    best = Some((k, s, moved));
                }
            }
            if let Some((k, s, moved)) = best {
                choice[e] = k;
                (score, totals) = (s, moved);
                changed = true;
            }
        }
        if !changed {
            converged = true;
            break;
        }
    }
    let totals = joint(c, &choice);
    let score = goal.score(&totals);
    Ascent {
        choice,
        totals,
        score,
        passes,
        converged,
    }
}

/// `a` strictly ahead of `b` by [`rank`] (a tie keeps `b`).
fn better(a: &Score, b: &Score) -> bool {
    rank(&[b.clone(), a.clone()])[0] == 1
}

fn add(into: &mut Totals, from: &Totals, sign: f64) {
    for (s, metrics) in from {
        let cell = into.entry(*s).or_default();
        for (m, v) in metrics {
            *cell.entry(m.clone()).or_insert(0.0) += sign * v;
        }
    }
}

#[cfg(test)]
#[path = "per_entity_tests.rs"]
mod tests;
