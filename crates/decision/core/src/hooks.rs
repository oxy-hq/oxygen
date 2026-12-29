//! What a run asks its caller while it runs (design §4.8): whether to stop, and whether a
//! batch already finished in an earlier attempt.
//!
//! **Stopping** is checked before every step of every step-loop batch. [`Stop::Cancelled`]
//! ends the run with [`crate::DecisionError::Cancelled`]; [`Stop::WallTime`] abandons the
//! batch in flight and returns the result built from the batches that finished, marked
//! [`crate::run::Partial`].
//!
//! **Resuming**: the search is deterministic, so a re-run proposes the same work in the
//! same order. Before running a batch the engine asks [`RunHooks::load`] for its totals by
//! [`BatchKey`]; after running one it hands them to [`RunHooks::save`]. A batch whose totals
//! load is not run again. A resume may cut its batches differently (another
//! `max_rows_per_batch`), so a store answers per `(candidate, scenario)` pair, not per batch;
//! a batch only partly stored is run again whole. Only scoring batches are checkpoints:
//! sensitivity re-runs (an edge pinned at one end of its range) and batches of a run that
//! keeps detail are neither loaded nor saved, and a resume recomputes them.
//!
//! **A per-entity run saves only its baseline** (DE-24): its shared search holds every
//! parameter, so the baseline is the one candidate it scores. A resume recomputes the
//! per-entity levels, the chosen vector and the holdout, on the original wall clock.

use std::collections::BTreeMap;

/// Why a run should stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Someone asked: the run fails with `DecisionError::Cancelled`.
    Cancelled,
    /// Out of time: the run ends partial, with what finished.
    WallTime,
}

/// One step-loop batch as the step loop runs it (after `max_rows_per_batch` splitting):
/// the candidates by the id the search gave them (in `evaluate`, the position in its
/// results, the baseline 0), and the scenario ids. The set of pairs to look up, not an
/// identity: the pairs may have been saved in other batches.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BatchKey {
    pub candidates: Vec<usize>,
    pub scenarios: Vec<u32>,
}

/// Candidate id → scenario id → metric → the total over entities and steps.
///
/// A pair whose `multiply` causal edge was floored at 0 (`crate::causal`) also carries
/// `causal_floor_hits:<edge>` → the floored row-steps, so a resumed run reports the counts
/// the original batches saw. The `:` keeps the key off every metric name (an identifier).
pub type BatchTotals = BTreeMap<usize, BTreeMap<u32, BTreeMap<String, f64>>>;

/// The [`BatchTotals`] key prefix of a causal edge's floor count.
pub const FLOOR_HITS_PREFIX: &str = "causal_floor_hits:";

/// Only scoring batches are checkpoints. A run that keeps detail resumes by recomputing
/// those batches (detail is derived output, never stored here), and sensitivity re-runs are
/// recomputed too; neither reaches [`RunHooks::load`] or [`RunHooks::save`].
pub trait RunHooks {
    /// Checked before every step.
    fn stop(&self) -> Option<Stop>;

    /// The totals of a batch finished earlier: `Some` only when every `(candidate,
    /// scenario)` pair of `key` is stored. A load missing a pair is run again.
    fn load(&mut self, key: &BatchKey) -> Option<BatchTotals>;

    /// A batch finished; `Err` fails the run (`DecisionError::Hook`).
    fn save(&mut self, key: &BatchKey, totals: &BatchTotals) -> Result<(), String>;
}

/// Never stops, loads nothing, saves nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoHooks;

impl RunHooks for NoHooks {
    fn stop(&self) -> Option<Stop> {
        None
    }

    fn load(&mut self, _: &BatchKey) -> Option<BatchTotals> {
        None
    }

    fn save(&mut self, _: &BatchKey, _: &BatchTotals) -> Result<(), String> {
        Ok(())
    }
}
