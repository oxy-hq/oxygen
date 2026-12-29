//! The public run drivers (design §4.6–§4.8): [`evaluate`] simulates parameters a planner
//! typed, [`optimize`] searches them. Both compile everything and refuse up front — no
//! entities, a spec or wiring problem, an unknown override, a run over budget — before the
//! module is called once, then step the work in batches of at most
//! [`Budgets::max_rows_per_batch`] rows.
//!
//! **The baseline** is the live parameters ([`RunInput::current`], completed from the spec
//! defaults where partial), or the spec defaults when there are none. It is always
//! simulated, on every scenario, and every other candidate is paired against it.
//!
//! **Hand overrides** hold one entity's rows of one parameter at a fixed value in every
//! candidate, so the rest of the run sees that entity as it will really run.
//!
//! **Coded business logic**: a spec without `business_logic:` calls the module export
//! [`CODED_BUSINESS_LOGIC`] (design §4.3); its metrics may read the actions they name as
//! `action.<x>`, and one no policy set is an error at run time, never a silent 0.

use std::collections::BTreeMap;

use crate::DecisionError;
use crate::causal::CoefficientRange;
use crate::compare::{EdgeSensitivity, MetricDiff, ParameterSensitivity};
use crate::detail::{DetailRow, summarize_detail};
use crate::goal::Score;
use crate::hooks::{RunHooks, Stop};
use crate::inputs::InputSource;
use crate::metrics::MetricSummary;
use crate::module::{InitialState, Module};
use crate::search::{Candidate, Draws, Evaluated, Search};
use crate::spec::{DecisionSpec, EdgeSource};
use crate::step::Detail;

mod batches;
mod per_entity;
mod prepare;
mod results;
#[cfg(test)]
mod tests;

pub use per_entity::{PerEntityChoice, PerEntityResult};
pub use prepare::{entity_live_problem, override_problem};

/// The module export that runs coded business logic (design §4.3): the spec names none.
pub const CODED_BUSINESS_LOGIC: &str = "businessLogic";

/// Everything one run needs besides the candidates.
pub struct RunInput<'a> {
    pub spec: &'a DecisionSpec,
    /// Entity keys, in the order of `initial`'s rows.
    pub entities: Vec<String>,
    pub initial: InitialState,
    /// One source per declared input.
    pub inputs: BTreeMap<String, Box<dyn InputSource + 'a>>,
    pub module: &'a mut dyn Module,
    /// Coefficients for `fitted` / `measured` edges.
    pub external_coefficients: BTreeMap<String, CoefficientRange>,
    /// The live parameters, from `currentParameters()`; `None` → the spec `default:`s.
    pub current: Option<Candidate>,
    /// Hand overrides in force, from `currentParameters()`.
    pub overrides: Vec<Override>,
    /// Per-entity live values of `per_entity` parameters, from `currentParameters()`: an
    /// entity's own live value where it differs from `current`. Unlike an override, the
    /// per-entity search moves it (its levels are built around it).
    pub entity_live: Vec<Override>,
    pub budgets: Budgets,
    /// Asked before every step whether to stop, and around every batch whether it already
    /// finished in an earlier attempt ([`crate::hooks`]).
    pub hooks: &'a mut dyn RunHooks,
    /// Where every step's rows go for the `measure:` metrics; a spec with one is refused
    /// without it.
    pub rows: Option<&'a dyn crate::rows::RowSinks>,
}

/// Holds `parameter` at `value` for `entity`'s rows in every candidate (design §4.6, "hand
/// overrides are fixed").
#[derive(Clone, Debug, PartialEq)]
pub struct Override {
    pub entity: String,
    pub parameter: String,
    pub value: f64,
}

/// Hard limits, checked before anything runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budgets {
    /// Entities × scenarios × steps × candidate runs: for `optimize` the search's first-round
    /// candidates plus four edge-sensitivity re-runs (best and baseline, low and high) per ranged `assumed` edge, for
    /// `evaluate` the baseline plus the given candidates.
    pub max_cells: u64,
    /// Rows (candidates × scenarios × entities) per step-loop batch. A batch never splits
    /// the entities, so one scenario of one candidate is the smallest; 0 counts as 1.
    pub max_rows_per_batch: usize,
}

impl Default for Budgets {
    /// Generous engine defaults; the server's caps are phase 2's.
    fn default() -> Self {
        Self {
            max_cells: 20_000_000_000,
            max_rows_per_batch: 1_000_000,
        }
    }
}

#[derive(PartialEq, Debug)]
pub struct EvaluateResult {
    /// The baseline first, then the given candidates in order.
    pub candidates: Vec<CandidateResult>,
    /// Per candidate, in the same order, when asked for: rows `scenario × entities + entity`.
    pub detail: Option<Vec<Detail>>,
    /// [`EvaluateResult::detail`] summarized across scenarios (one row per candidate ×
    /// entity × step × field), when asked for.
    pub detail_rows: Option<Vec<DetailRow>>,
    /// Set when the run stopped at wall time.
    pub partial: Option<Partial>,
    /// Per `multiply` causal edge, how many row-steps (entity × scenario × candidate × step)
    /// its factor was floored at 0 (`crate::causal`), over every batch scored; an edge
    /// never floored is absent. Non-empty means the edge's shape and coefficient drove an
    /// input below zero somewhere: likely a misspecified edge.
    pub causal_floor_hits: BTreeMap<String, u64>,
}

#[derive(PartialEq, Debug)]
pub struct OptimizeResult {
    pub baseline: CandidateResult,
    /// Up to `search.top_k` feasible candidates on every scenario, best first: the search's
    /// top, less any that breaks a constraint on the holdout
    /// ([`CandidateResult::holdout_infeasible`]), which lead `infeasible` instead.
    pub top: Vec<CandidateResult>,
    /// Every infeasible candidate: first the search's top that broke a constraint only on
    /// the holdout, best ranked first; then every one the search evaluated infeasible, the
    /// baseline among them when it is: first those scored on every scenario, best ranked first, then those halving
    /// cut early, most scenarios first. A cut candidate's metrics and score summarize only the
    /// scenarios it was scored on, and each `vs_baseline` entry's `n_pairs` says how many.
    pub infeasible: Vec<CandidateResult>,
    /// Around the best candidate (`top[0]`, else the best-ranked infeasible one).
    pub parameters: Vec<ParameterSensitivity>,
    /// The best candidate's and the baseline's score with each `assumed` ranged edge pinned
    /// low and high.
    pub edges: Vec<EdgeSensitivity>,
    /// Every causal edge with its source, in declaration order.
    pub edges_used: Vec<(String, EdgeSource)>,
    pub overridden: Vec<Override>,
    /// When asked for: the baseline (candidate 0) and `top` (1.., in order) re-run on every
    /// scenario, summarized across scenarios. `None` when not asked for, or when wall time
    /// cut the re-run (then `partial` is set): never some candidates only.
    pub detail: Option<Vec<DetailRow>>,
    /// Set when the run stopped at wall time.
    pub partial: Option<Partial>,
    /// As [`EvaluateResult::causal_floor_hits`], over the search's batches (sensitivity and
    /// detail re-runs repeat scored candidates and are not counted).
    pub causal_floor_hits: BTreeMap<String, u64>,
    /// The per-entity search's suggestion, when the spec has `per_entity` parameters it
    /// moves (every other parameter then stays live, so `top` is the baseline alone).
    /// `None` without any, or when wall time ran out before it finished.
    pub per_entity: Option<PerEntityResult>,
}

/// A run that stopped at wall time: the batch in flight was abandoned, and the result is
/// built from the batches that finished. A candidate cut short says so in
/// [`CandidateResult::scenarios_scored`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Partial {
    pub reason: Stop,
    /// Search (or `evaluate`) batches finished, run here or loaded, checkpointed or not
    /// (a run keeping detail saves none); sensitivity re-runs are not counted.
    pub batches_done: usize,
}

#[derive(PartialEq, Debug)]
pub struct CandidateResult {
    /// Every parameter, encoded as candidates are (bool 0/1, enum index).
    pub candidate: Candidate,
    /// The goal over every scenario (negated when minimizing: higher is better).
    pub score: Score,
    pub metrics: BTreeMap<String, MetricSummary>,
    /// Candidate minus baseline, per metric. For `optimize`'s top candidates (and those
    /// demoted from it, [`Self::holdout_infeasible`]) it is tested on fresh scenarios the
    /// search never scored (empty when wall time ran out first),
    /// since the scenarios they were picked on would count the luck the search selected
    /// for; `metrics` and `score` stay those of the search's scenarios. Those tests, over
    /// every top candidate (demoted included) and metric, are one family: each carries its
    /// Holm-adjusted p-value in `p_adjusted` beside the raw one (DE-28). Elsewhere
    /// `p_adjusted` is `None`.
    pub vs_baseline: Vec<MetricDiff>,
    /// How many scenarios scored this candidate: all of them unless halving cut it early.
    pub scenarios_scored: usize,
    /// For `optimize`'s baseline and top candidates: the goal re-scored on the fresh
    /// scenarios `vs_baseline` is tested on, which the search never saw. `score` is over the
    /// scenarios the candidate was picked on, so it reads high; this does not. `None`
    /// elsewhere, and when wall time ran out before the re-score.
    pub holdout: Option<Score>,
    /// A candidate the search ranked top whose `holdout` breaks a constraint its `score`
    /// met: feasible only on the scenarios it was picked on, so `optimize` lists it among
    /// the `infeasible`, not the `top`. `false` without a `holdout`.
    pub holdout_infeasible: bool,
}

/// How many scenarios a run draws inputs for: `optimize` also re-scores its top on as
/// many fresh scenarios past the spec's (the best-vs-baseline test), so a source that
/// draws a fixed count, such as a module's `sampler`, must draw this many.
pub fn scenarios_drawn(spec: &DecisionSpec, optimizing: bool) -> u32 {
    match optimizing {
        true => spec.scenarios.saturating_mul(2),
        false => spec.scenarios,
    }
}

/// Simulate the baseline and `candidates` on every scenario. A candidate that leaves a
/// parameter out takes the baseline's (live) value for it.
///
/// Out of wall time, the result is [`Partial`]: every candidate is still listed, each
/// summarizing the scenarios that finished (none for one never reached).
pub fn evaluate(
    input: RunInput,
    candidates: &[Candidate],
    keep_detail: bool,
) -> Result<EvaluateResult, DecisionError> {
    let keep = match keep_detail {
        true => Keep::DetailAndRows,
        false => Keep::Nothing,
    };
    simulate(input, candidates, keep)
}

/// [`evaluate`] for a caller that reads the raw [`EvaluateResult::detail`] itself, as a
/// backtest's report does: that is always kept, and [`EvaluateResult::detail_rows`] are built
/// only when `summarize` asks. With one scenario they are nearly one row per detail value,
/// about 60 times the raw detail's memory.
pub fn replay(
    input: RunInput,
    candidates: &[Candidate],
    summarize: bool,
) -> Result<EvaluateResult, DecisionError> {
    let keep = match summarize {
        true => Keep::DetailAndRows,
        false => Keep::Detail,
    };
    simulate(input, candidates, keep)
}

/// What a run keeps of its steps besides the metrics.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    Nothing,
    /// [`EvaluateResult::detail`].
    Detail,
    /// That and [`EvaluateResult::detail_rows`].
    DetailAndRows,
}

fn simulate(
    mut input: RunInput,
    candidates: &[Candidate],
    keep: Keep,
) -> Result<EvaluateResult, DecisionError> {
    let keep_detail = keep != Keep::Nothing;
    let spec = input.spec;
    let prep = prepare::prepare(&input)?;
    let all = prep.with_baseline(spec, candidates)?;
    prepare::check_budget(&input, all.len() as u64)?;
    let plan = prep.plan(spec, &prep.causal, input.rows);
    let scenarios: Vec<u32> = (0..spec.scenarios).collect();
    let refs: Vec<&Candidate> = all.iter().collect();
    let ids: Vec<usize> = (0..all.len()).collect();
    let run = batches::Work {
        ids: &ids,
        candidates: &refs,
        scenarios: &scenarios,
        keep_detail,
        keyed: true,
        per_entity: false,
    };
    let mut progress = batches::Progress::default();
    let scored = batches::run(&mut input, &plan, &prep.fixed, &run, &mut progress)?;
    let (evaluated, details): (Vec<Evaluated>, Vec<Detail>) = (all.into_iter())
        .zip(scored)
        .enumerate()
        .map(|(id, (candidate, s))| {
            let e = Evaluated {
                id,
                candidate,
                scenarios_scored: s.totals.len(),
                score: prep.goal.score(&s.totals),
                per_scenario: s.totals,
            };
            (e, s.detail.unwrap_or_default())
        })
        .unzip();
    let baseline = &evaluated[0];
    let detail_rows = (keep == Keep::DetailAndRows && progress.partial().is_none())
        .then(|| summarize_detail(spec, &input.entities, &details, &spec.quantiles));
    Ok(EvaluateResult {
        candidates: (evaluated.iter())
            .map(|e| results::candidate(spec, e, baseline))
            .collect::<Result<_, _>>()?,
        detail_rows,
        detail: keep_detail.then_some(details),
        partial: progress.partial(),
        causal_floor_hits: progress.floor_hits,
    })
}

/// Search the parameters (grid or successive halving, `search:`), then compare the best
/// against the baseline and measure parameter and edge sensitivity.
///
/// Out of wall time, the result is [`Partial`], built from the batches that finished: the
/// search stops where it is, and an edge whose sensitivity re-runs did not all finish is
/// left out of [`OptimizeResult::edges`].
pub fn optimize(mut input: RunInput, keep_detail: bool) -> Result<OptimizeResult, DecisionError> {
    let spec = input.spec;
    let prep = prepare::prepare(&input)?;
    prepare::check_grid(spec, &prep.space)?;
    let levels = per_entity::levels(&input, &prep)?;
    // Its contributions, the chosen vector simulated (DE-19), plus live and the chosen
    // vector on the holdout scenarios.
    let per_entity_runs = levels.as_ref().map_or(0, |l| l.width() as u64 + 3);
    prepare::check_budget(
        &input,
        prepare::optimize_candidates(spec, &prep.space, keep_detail)
            .saturating_add(per_entity_runs),
    )?;
    let plan = prep.plan(spec, &prep.causal, input.rows);
    let mut search = Search::new(
        &prep.space,
        prep.baseline.clone(),
        &spec.search,
        Draws {
            scenarios: spec.scenarios,
            seed: spec.seed,
        },
        prep.goal.clone(),
    );
    let mut progress = batches::Progress::default();
    while let Some(work) = search.next_batch() {
        let cands: Vec<Candidate> = (work.candidates.iter())
            .map(|&id| search.candidate(id).clone())
            .collect();
        let refs: Vec<&Candidate> = cands.iter().collect();
        let batch = batches::Work {
            ids: &work.candidates,
            candidates: &refs,
            scenarios: &work.scenarios,
            keep_detail: false,
            keyed: true,
            per_entity: false,
        };
        let scored = batches::run(&mut input, &plan, &prep.fixed, &batch, &mut progress)?;
        for (&id, s) in work.candidates.iter().zip(scored) {
            search.record(id, s.totals);
        }
        if progress.stopped {
            break;
        }
    }
    let mut out = results::optimized(
        &mut input,
        &prep,
        search.finish(),
        keep_detail,
        &mut progress,
    )?;
    if let Some(levels) = levels
        && !progress.stopped
    {
        out.per_entity = per_entity::search(&mut input, &prep, &levels, &mut progress)?;
        out.partial = progress.partial();
    }
    Ok(out)
}
