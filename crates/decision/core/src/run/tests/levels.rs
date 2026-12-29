//! A per-entity search's levels are checkpoints (DE-24): a resume loads the ones an earlier
//! attempt finished and answers what an uninterrupted run answers.

use super::*;
use crate::hooks::{BatchKey, BatchTotals, LevelKey, LevelTotals, RunHooks, Stop};

/// Module calls in one batch: one per step.
const CALLS_PER_BATCH: usize = 12;

/// Keeps levels per (level, scenario) and answers with the scenarios it has, as the database
/// does. Scoring batches are never
/// stored, so every call saved is a level's.
#[derive(Default)]
struct LevelStore {
    levels: BTreeMap<(usize, u32), BTreeMap<String, Vec<f64>>>,
    saves: usize,
    /// Cancelled once this many level batches are saved.
    cancel_after: Option<usize>,
}

impl RunHooks for LevelStore {
    fn stop(&self) -> Option<Stop> {
        (self.cancel_after.is_some_and(|k| self.saves >= k)).then_some(Stop::Cancelled)
    }

    fn load(&mut self, _: &BatchKey) -> Option<BatchTotals> {
        None
    }

    fn save(&mut self, _: &BatchKey, _: &BatchTotals) -> Result<(), String> {
        Ok(())
    }

    fn load_level(&mut self, key: &LevelKey) -> Option<LevelTotals> {
        let stored = |s: &u32| Some((*s, self.levels.get(&(key.level, *s))?.clone()));
        Some(key.scenarios.iter().filter_map(stored).collect())
    }

    fn save_level(&mut self, key: &LevelKey, totals: &LevelTotals) -> Result<(), String> {
        self.saves += 1;
        assert!(key.scenarios.iter().eq(totals.keys()), "{key:?}");
        for (s, metrics) in totals {
            self.levels.insert((key.level, *s), metrics.clone());
        }
        Ok(())
    }
}

/// The unit decision searched per entity, with a metric its goal does not read.
fn spec() -> DecisionSpec {
    let mut spec = spec::parse(&UNIT.replace(
        r#"metrics: { m: { sum: "x" } }"#,
        r#"metrics: { m: { sum: "x" }, unread: { sum: "level" } }"#,
    ))
    .unwrap();
    spec.per_entity.insert("knob".into());
    spec
}

/// `optimize` over two entities (40 rows a simulation) at `cap` rows a batch: its result and
/// its module calls.
fn optimize_at(
    spec: &DecisionSpec,
    cap: usize,
    hooks: &mut LevelStore,
) -> (Result<OptimizeResult, DecisionError>, usize) {
    let mut m = Knob {
        noisy: true,
        ..Knob::default()
    };
    let mut run = input(spec, &mut m, &["a", "b"]);
    run.budgets.max_rows_per_batch = cap;
    run.hooks = hooks;
    let out = optimize(run, false);
    (out, m.calls)
}

/// What a run cancelled after `saves` level batches at `cap` rows a batch leaves stored.
fn interrupted(spec: &DecisionSpec, cap: usize, saves: usize) -> LevelStore {
    let mut cut = LevelStore {
        cancel_after: Some(saves),
        ..LevelStore::default()
    };
    let (out, _) = optimize_at(spec, cap, &mut cut);
    assert!(
        matches!(out, Err(DecisionError::Cancelled { .. })),
        "cut after {saves} level batches: {out:?}"
    );
    LevelStore {
        levels: cut.levels,
        ..LevelStore::default()
    }
}

/// A resume calls the module for no level that is stored, at the batch size it was cut at or
/// another, and returns the uninterrupted run's result.
#[test]
fn a_resume_loads_the_levels_that_finished() -> Result<(), DecisionError> {
    let spec = spec();
    for (cut_at, saves, cap, loaded, why) in [
        (40, 3, 40, 3, "a batch a level"),
        (40, 3, 10, 12, "stored whole, loaded in quarters"),
        (10, 6, 10, 6, "a level and a half, in quarters"),
        (10, 6, 40, 1, "the half-stored level runs again whole"),
    ] {
        let (whole, whole_calls) = optimize_at(&spec, cap, &mut LevelStore::default());
        let mut resumed = interrupted(&spec, cut_at, saves);
        let (out, calls) = optimize_at(&spec, cap, &mut resumed);
        assert_eq!(whole_calls - calls, loaded * CALLS_PER_BATCH, "{why}");
        assert_eq!(out?, whole?, "{why}");
    }
    Ok(())
}

/// A stored level that lacks an entity or a metric the goal reads is run again, not trusted.
#[test]
fn an_incomplete_stored_level_runs_again() -> Result<(), DecisionError> {
    let spec = spec();
    let (whole, whole_calls) = optimize_at(&spec, 40, &mut LevelStore::default());
    let whole = whole?;
    let damage: [fn(&mut BTreeMap<String, Vec<f64>>); 2] = [
        |metrics| metrics.values_mut().for_each(|v| v.truncate(1)),
        BTreeMap::clear,
    ];
    for hurt in damage {
        let mut resumed = interrupted(&spec, 40, 3);
        hurt(resumed.levels.get_mut(&(1, 7)).expect("level 1 is stored"));
        let (out, calls) = optimize_at(&spec, 40, &mut resumed);
        assert_eq!(whole_calls - calls, 2 * CALLS_PER_BATCH, "levels 0 and 2");
        assert_eq!(out?, whole);
    }
    Ok(())
}

/// Only what the search ranks on is stored, one number per entity; a run that searches
/// nothing per entity stores no level.
#[test]
fn a_level_keeps_only_what_the_goal_reads() -> Result<(), DecisionError> {
    let mut store = LevelStore::default();
    optimize_at(&spec(), 40, &mut store).0?;
    assert_eq!(store.saves, 7, "one per level of `knob`");
    for metrics in store.levels.values() {
        let kept: Vec<(&str, usize)> = metrics.iter().map(|(m, v)| (m.as_str(), v.len())).collect();
        assert_eq!(kept, [("m", 2)]);
    }
    let mut shared = LevelStore::default();
    optimize_at(&unit(), 40, &mut shared).0?;
    assert_eq!(shared.saves, 0);
    Ok(())
}
