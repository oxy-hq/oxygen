//! The per-entity search's simulation (design §1): each entity's levels around its own
//! live value, every entity's contribution under each level, the ascent
//! ([`crate::search::per_entity`]), the chosen vector simulated whole on the search's
//! scenarios (DE-19), and re-scored against live on the holdout scenarios.
//!
//! The ascent ranks on a prediction: the sum of each entity's contribution, each measured
//! beside the other entities at that simulation's level. That sum is the chosen vector's
//! totals only while entities add up. A coded policy can couple them (a budget shared across
//! entities), so the reported score is the chosen vector simulated, and the prediction
//! stays beside it with the gap between the two.
//!
//! One simulation per level index `k`: every entity at its own `k`-th level (an entity
//! with fewer levels at its live one), per-entity totals kept. So the cost is the most
//! levels any entity has, not their product over entities. Hand overrides are applied
//! last and an overridden (entity, parameter) has its override as its one level.
//!
//! Each level is a checkpoint (DE-24): a resume loads the ones that finished. The chosen
//! vector's simulation and the holdout, three simulations in all, run again.

use std::collections::BTreeMap;

use super::batches::{self, Level, Progress, Work};
use super::prepare::{Held, HeldValues, Prepared};
use super::{RunInput, results};
use crate::DecisionError;
use crate::compare::{MetricDiff, adjust_holm, compare};
use crate::goal::Score;
use crate::metrics::{MetricSummary, summarize};
use crate::search::per_entity::{Contributions, ascend};
use crate::search::{Candidate, Evaluated, ParameterSpace, searched_per_entity};
use crate::spec::{DecisionSpec, SpecError};

/// What the per-entity search suggests.
#[derive(Clone, Debug, PartialEq)]
pub struct PerEntityResult {
    /// One row per entity and searched parameter, the entity's live value beside the
    /// suggested one (equal where live stays best).
    pub rows: Vec<PerEntityChoice>,
    /// The chosen vector simulated on the search's scenarios: its score (constraint
    /// feasibility included) and metrics.
    pub score: Score,
    pub metrics: BTreeMap<String, MetricSummary>,
    /// The score the ascent ranked by: the entities' contributions summed (DE-19).
    pub predicted: Score,
    /// `score` minus `predicted` in the goal's value; zero to rounding when entities add up,
    /// so a gap says the module couples entities and the ascent's ranking (and its "never
    /// worse than live") held for the prediction, not for the simulation. `None` when
    /// either value is (an infeasible score has none).
    pub additivity_gap: Option<f64>,
    /// The chosen vector minus live, paired on the holdout scenarios the ascent never saw;
    /// empty when wall time ran out first. Its tests, one per metric, are one family, so
    /// each carries its Holm-adjusted p-value in `p_adjusted` (DE-28).
    pub vs_baseline: Vec<MetricDiff>,
    /// Coordinate-ascent passes, and whether the last changed nothing. A quantile goal or
    /// a constraint over totals makes the result a local optimum, never worse than live by
    /// `predicted`.
    pub passes: usize,
    pub converged: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PerEntityChoice {
    pub entity: String,
    pub parameter: String,
    pub live: f64,
    pub suggested: f64,
}

/// Per entity: each level's values (one per searched parameter, in `params` order) and
/// which level is live.
pub(super) struct Levels {
    pub params: Vec<String>,
    pub per_entity: Vec<Vec<Vec<f64>>>,
    pub live: Vec<usize>,
}

impl Levels {
    /// The most levels any entity has: the simulations the contributions take.
    pub fn width(&self) -> usize {
        self.per_entity.iter().map(Vec::len).max().unwrap_or(0)
    }
}

/// Each entity's level set, refused when one entity's product exceeds `search.budget`.
pub(super) fn levels(input: &RunInput, prep: &Prepared) -> Result<Option<Levels>, DecisionError> {
    let spec = input.spec;
    let params = searched_per_entity(spec);
    if params.is_empty() {
        return Ok(None);
    }
    let mut per_entity = Vec::with_capacity(input.entities.len());
    let mut live = Vec::with_capacity(input.entities.len());
    let mut problems = vec![];
    // Resolved once: a reverse scan per entity and parameter was quadratic (DE-05).
    let held = Resolved {
        overrides: HeldValues::resolve(&prep.held, input.entities.len()),
        live: HeldValues::resolve(&prep.entity_live, input.entities.len()),
        baseline: &prep.baseline,
    };
    for (e, name) in input.entities.iter().enumerate() {
        let mut at = vec![];
        let mut options_per_param = Vec::with_capacity(params.len());
        for p in &params {
            let (value, fixed) = held.entity_value(e, p);
            options_per_param.push(match fixed {
                true => vec![value],
                false => one_parameter_levels(spec, p, value),
            });
            at.push(value);
        }
        // Sized before it is built: a product over budget is refused, never allocated.
        let size = (options_per_param.iter()).fold(1u128, |n, o| n.saturating_mul(o.len() as u128));
        if size > spec.search.budget as u128 {
            problems.push(format!(
                "entity `{name}` has {size} per-entity levels, over search.budget {}; narrow \
                 the parameters' max_step or step",
                spec.search.budget
            ));
            continue;
        }
        let mut combos: Vec<Vec<f64>> = vec![vec![]];
        for options in &options_per_param {
            combos = (combos.iter())
                .flat_map(|c| options.iter().map(move |v| [c.as_slice(), &[*v]].concat()))
                .collect();
        }
        let live_at = combos.iter().position(|c| *c == at).unwrap_or(0);
        per_entity.push(combos);
        live.push(live_at);
    }
    if !problems.is_empty() {
        problems.truncate(5);
        return Err(SpecError { problems }.into());
    }
    Ok(Some(Levels {
        params,
        per_entity,
        live,
    }))
}

/// The run's held rows, resolved per entity.
struct Resolved<'p> {
    overrides: HeldValues,
    live: HeldValues,
    baseline: &'p Candidate,
}

impl Resolved<'_> {
    /// Entity `e`'s live value of `p` (its per-entity live value, else the run's), and
    /// whether a hand override fixes it.
    fn entity_value(&self, e: usize, p: &str) -> (f64, bool) {
        match self.overrides.get(e, p) {
            Some(v) => (v, true),
            None => (self.live.get(e, p).unwrap_or(self.baseline[p]), false),
        }
    }
}

/// `p`'s levels around `live`, as the shared search builds them (`max_step` included).
fn one_parameter_levels(spec: &DecisionSpec, p: &str, live: f64) -> Vec<f64> {
    let one = BTreeMap::from([(p.to_string(), spec.parameters[p].clone())]);
    let space = ParameterSpace::new(&one, &Candidate::from([(p.to_string(), live)]));
    space.levels(p).to_vec()
}

/// Every entity's rows at its level `pick(e)`.
fn rows_at(levels: &Levels, pick: impl Fn(usize) -> usize) -> Vec<Held> {
    let mut out = vec![];
    for (e, combos) in levels.per_entity.iter().enumerate() {
        let values = &combos[pick(e)];
        for (p, v) in levels.params.iter().zip(values) {
            out.push(Held {
                entity: e,
                parameter: p.clone(),
                value: *v,
            });
        }
    }
    out
}

/// Search, then re-score; `None` once out of wall time.
pub(super) fn search(
    input: &mut RunInput,
    prep: &Prepared,
    levels: &Levels,
    progress: &mut Progress,
) -> Result<Option<PerEntityResult>, DecisionError> {
    let spec = input.spec;
    let scenarios: Vec<u32> = (0..spec.scenarios).collect();
    let mut contributions = Contributions::new(&prep.goal, &scenarios, levels.live.clone());
    let metrics = prep.goal.reads();
    for k in 0..levels.width() {
        let pick = |e: usize| match k < levels.per_entity[e].len() {
            true => k,
            false => levels.live[e],
        };
        let rows = rows_at(levels, pick);
        let level = Some(Level {
            index: k,
            metrics: &metrics,
        });
        let Some(by_entity) = simulate(input, prep, (&rows, &scenarios), level, progress)? else {
            return Ok(None);
        };
        // Packed as it arrives: every level's maps at once could take a gigabyte (DE-22).
        for (e, totals) in by_entity.entities.iter().enumerate() {
            if k < levels.per_entity[e].len() {
                contributions.push(e, totals);
            }
        }
    }
    let ascent = ascend(&contributions, &prep.goal);
    let chosen = rows_at(levels, |e| ascent.choice[e]);
    let Some(simulated) = simulate(input, prep, (&chosen, &scenarios), None, progress)? else {
        return Ok(None);
    };
    let score = prep.goal.score(&simulated.totals);
    let vs_baseline = holdout(input, prep, levels, &ascent.choice, progress)?;
    let rows = choices(input, levels, &ascent.choice);
    Ok(Some(PerEntityResult {
        rows,
        metrics: summarize(&simulated.totals, &spec.quantiles)?,
        additivity_gap: score.value.zip(ascent.score.value).map(|(s, p)| s - p),
        score,
        predicted: ascent.score,
        vs_baseline,
        passes: ascent.passes,
        converged: ascent.converged,
    }))
}

/// One simulation of the baseline candidate with `rows` between the per-entity live
/// values and the hand overrides.
fn simulate(
    input: &mut RunInput,
    prep: &Prepared,
    (rows, scenarios): (&[Held], &[u32]),
    level: Option<Level>,
    progress: &mut Progress,
) -> Result<Option<batches::Scored>, DecisionError> {
    let held: Vec<Held> = (prep.entity_live.iter())
        .chain(rows)
        .chain(&prep.held)
        .cloned()
        .collect();
    let plan = prep.plan(input.spec, &prep.causal, input.rows);
    let work = Work {
        ids: &[0],
        candidates: &[&prep.baseline],
        scenarios,
        keep_detail: false,
        keyed: false,
        level,
    };
    let mut scored = batches::run(input, &plan, &held, &work, progress)?;
    match progress.stopped {
        true => Ok(None),
        false => Ok(scored.pop()),
    }
}

/// The chosen vector minus live on the holdout scenarios; empty once out of wall time.
fn holdout(
    input: &mut RunInput,
    prep: &Prepared,
    levels: &Levels,
    choice: &[usize],
    progress: &mut Progress,
) -> Result<Vec<MetricDiff>, DecisionError> {
    let scenarios = results::holdout_scenarios(input.spec);
    let live = rows_at(levels, |e| levels.live[e]);
    let chosen = rows_at(levels, |e| choice[e]);
    let (Some(base), Some(picked)) = (
        simulate(input, prep, (&live, &scenarios), None, progress)?,
        simulate(input, prep, (&chosen, &scenarios), None, progress)?,
    ) else {
        return Ok(vec![]);
    };
    let evaluated = |id, s: batches::Scored| Evaluated {
        id,
        candidate: prep.baseline.clone(),
        scenarios_scored: s.totals.len(),
        score: prep.goal.score(&s.totals),
        per_scenario: s.totals,
    };
    let mut diffs = compare(&evaluated(1, picked), &evaluated(0, base))?;
    adjust_holm(diffs.iter_mut());
    Ok(diffs)
}

fn choices(input: &RunInput, levels: &Levels, choice: &[usize]) -> Vec<PerEntityChoice> {
    let mut out = vec![];
    for (e, entity) in input.entities.iter().enumerate() {
        let (live, chosen) = (
            &levels.per_entity[e][levels.live[e]],
            &levels.per_entity[e][choice[e]],
        );
        for (i, p) in levels.params.iter().enumerate() {
            out.push(PerEntityChoice {
                entity: entity.clone(),
                parameter: p.clone(),
                live: live[i],
                suggested: chosen[i],
            });
        }
    }
    out
}
