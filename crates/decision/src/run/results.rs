//! From evaluated candidates to results: summaries, paired comparisons and sensitivity.

use std::collections::BTreeMap;

use super::batches::{self, Progress, Work};
use super::prepare::Prepared;
use super::{CandidateResult, OptimizeResult, RunInput};
use crate::DecisionError;
use crate::causal::CausalGraph;
use crate::compare::{EdgeEnds, EdgeSensitivity, compare, parameter_sensitivity};
use crate::detail::{DetailRow, summarize_detail};
use crate::goal::Score;
use crate::metrics::summarize;
use crate::search::Candidate;
use crate::search::{Evaluated, SearchResult};
use crate::spec::{DecisionSpec, EdgeSource, RangeSpec};
use crate::step::Detail;

/// One candidate's summaries and its paired difference against `baseline`.
pub(super) fn candidate(
    spec: &DecisionSpec,
    e: &Evaluated,
    baseline: &Evaluated,
) -> Result<CandidateResult, DecisionError> {
    let metrics = summarize(&e.per_scenario, &spec.quantiles).map_err(|err| match err {
        DecisionError::NonFiniteSummary { metric, what, .. } => DecisionError::NonFiniteSummary {
            metric,
            candidate: e.id,
            what,
        },
        other => other,
    })?;
    Ok(CandidateResult {
        candidate: e.candidate.clone(),
        score: e.score.clone(),
        metrics,
        vs_baseline: compare(e, baseline)?,
        scenarios_scored: e.scenarios_scored,
        holdout: None,
        holdout_infeasible: false,
    })
}

/// The baseline and the top candidates as results. With `fresh` (the baseline's and each
/// top's re-score on the holdout), each carries its score there, and each top its paired
/// test against the baseline there.
fn scored(
    baseline: &Evaluated,
    top: &[&Evaluated],
    fresh: Option<&(Evaluated, Vec<Evaluated>)>,
    result_of: &dyn Fn(&Evaluated) -> Result<CandidateResult, DecisionError>,
) -> Result<(CandidateResult, Vec<CandidateResult>), DecisionError> {
    let mut base = result_of(baseline)?;
    base.holdout = fresh.map(|(b, _)| b.score.clone());
    let top = (top.iter().enumerate())
        .map(|(i, e)| {
            let mut r = result_of(e)?;
            r.vs_baseline = vec![];
            if let Some((b, picked)) = fresh {
                r.vs_baseline = compare(&picked[i], b)?;
                r.holdout_infeasible = breaks_only_on_holdout(&r.score, &picked[i].score);
                r.holdout = Some(picked[i].score.clone());
            }
            Ok(r)
        })
        .collect::<Result<_, DecisionError>>()?;
    Ok((base, top))
}

/// Whether `holdout` violates a constraint `in_sample` met.
fn breaks_only_on_holdout(in_sample: &Score, holdout: &Score) -> bool {
    (holdout.violations.iter())
        .any(|v| (in_sample.violations.iter()).all(|met| met.constraint != v.constraint))
}

/// The baseline as a candidate never scored: what stands in for it when the run stopped
/// before its first batch finished.
fn unscored_baseline(prep: &Prepared, id: usize) -> Evaluated {
    Evaluated {
        id,
        candidate: prep.baseline.clone(),
        scenarios_scored: 0,
        score: prep.goal.score(&BTreeMap::new()),
        per_scenario: BTreeMap::new(),
    }
}

/// The search's result as the planner sees it.
pub(super) fn optimized(
    input: &mut RunInput,
    prep: &Prepared,
    result: SearchResult,
    keep_detail: bool,
    progress: &mut Progress,
) -> Result<OptimizeResult, DecisionError> {
    let spec = input.spec;
    let full = spec.scenarios as usize;
    let evaluated = &result.evaluated;
    let find = |id: usize| {
        (evaluated.iter())
            .find(|e| e.id == id)
            .expect("the search returns only evaluated ids")
    };
    // The search keeps the baseline in every round, so it has every scenario, unless the
    // run stopped at wall time before its first batch finished.
    let unscored = unscored_baseline(prep, result.baseline);
    let baseline = (evaluated.iter())
        .find(|e| e.id == result.baseline)
        .unwrap_or(&unscored);
    let on_all = |e: &&Evaluated| e.scenarios_scored == full;
    // `evaluated` lists the full-scenario candidates first, best ranked first.
    let best = (result.top_k.first().map(|&id| find(id)))
        .or_else(|| evaluated.iter().find(on_all))
        .unwrap_or(baseline);
    let top: Vec<&Evaluated> = result.top_k.iter().map(|&id| find(id)).collect();
    let fresh = holdout(input, prep, baseline, &top, progress)?;
    let edges = edge_sensitivity(input, prep, best, baseline, progress)?;
    let result_of = |e: &Evaluated| candidate(spec, e, baseline);
    let detail = match keep_detail {
        true => detail_rows(input, prep, baseline, &top, progress)?,
        false => None,
    };
    let (baseline_result, top_results) = scored(baseline, &top, fresh.as_ref(), &result_of)?;
    Ok(OptimizeResult {
        baseline: baseline_result,
        top: top_results,
        infeasible: (evaluated.iter())
            .filter(|e| !e.score.feasible)
            .map(result_of)
            .collect::<Result<_, _>>()?,
        parameters: parameter_sensitivity(best, evaluated, full),
        edges,
        edges_used: (prep.causal.edges().iter())
            .map(|e| (e.name().to_string(), e.source()))
            .collect(),
        overridden: input.overrides.clone(),
        detail,
        partial: progress.partial(),
        causal_floor_hits: progress.floor_hits.clone(),
        per_entity: None,
    })
}

/// The scenario ids the best-vs-baseline test runs on: `scenarios..2·scenarios`, which the
/// search never scored. Every stream is keyed by scenario id, so these are fresh draws of
/// the same inputs, coefficients and module noise, fixed by the seed.
pub(super) fn holdout_scenarios(spec: &DecisionSpec) -> Vec<u32> {
    (spec.scenarios..super::scenarios_drawn(spec, true)).collect()
}

/// The baseline and `top` re-scored on [`holdout_scenarios`], for their paired test.
///
/// The search picks `top` as the candidates that did best on its own scenarios, so testing
/// them against the baseline on those same scenarios counts the luck it selected for: with
/// many candidates and no real difference, the winner still reads as significant. Not
/// loaded or saved, and `None` once out of wall time: the top then carry no comparison
/// rather than the biased one.
fn holdout(
    input: &mut RunInput,
    prep: &Prepared,
    baseline: &Evaluated,
    top: &[&Evaluated],
    progress: &mut Progress,
) -> Result<Option<(Evaluated, Vec<Evaluated>)>, DecisionError> {
    if progress.stopped || top.is_empty() {
        return Ok(None);
    }
    let spec = input.spec;
    let plan = prep.plan(spec, &prep.causal, input.rows);
    let scenarios = holdout_scenarios(spec);
    // Once each: the batch splits its totals back by id, so a repeated id (the best is
    // the baseline) would come back empty the second time.
    let mut picked: Vec<&Evaluated> = vec![baseline];
    for e in top {
        if picked.iter().all(|p| p.id != e.id) {
            picked.push(e);
        }
    }
    let ids: Vec<usize> = picked.iter().map(|e| e.id).collect();
    let candidates: Vec<&Candidate> = picked.iter().map(|e| &e.candidate).collect();
    let work = Work {
        ids: &ids,
        candidates: &candidates,
        scenarios: &scenarios,
        keep_detail: false,
        keyed: false,
        per_entity: false,
    };
    let scored = batches::run(input, &plan, &prep.fixed, &work, progress)?;
    if progress.stopped {
        return Ok(None);
    }
    let fresh: Vec<Evaluated> = (picked.iter().zip(scored))
        .map(|(e, s)| Evaluated {
            id: e.id,
            candidate: e.candidate.clone(),
            scenarios_scored: s.totals.len(),
            score: prep.goal.score(&s.totals),
            per_scenario: s.totals,
        })
        .collect();
    let of = |id: usize| {
        fresh
            .iter()
            .find(|f| f.id == id)
            .expect("every id re-scored")
            .clone()
    };
    Ok(Some((
        of(baseline.id),
        top.iter().map(|e| of(e.id)).collect(),
    )))
}

/// For each `assumed` edge with a `low..high` range: `best` and `baseline` re-run on every
/// scenario with the edge pinned at each end, and their scores there. When the best is the
/// baseline it is run once per end and `baseline` copies `best`. Out of wall time, the
/// edges whose re-runs all finished.
fn edge_sensitivity(
    input: &mut RunInput,
    prep: &Prepared,
    best: &Evaluated,
    baseline: &Evaluated,
    progress: &mut Progress,
) -> Result<Vec<EdgeSensitivity>, DecisionError> {
    let mut out = vec![];
    if progress.stopped {
        return Ok(out);
    }
    for (name, low, high) in ranged_edges(input.spec) {
        let mut ends = |e: &Evaluated| -> Result<EdgeEnds, DecisionError> {
            Ok(EdgeEnds {
                at_low: pinned_score(input, prep, e, (name, low), progress)?,
                at_high: pinned_score(input, prep, e, (name, high), progress)?,
            })
        };
        let best_ends = ends(best)?;
        let baseline_ends = match best.id == baseline.id {
            true => best_ends.clone(),
            false => ends(baseline)?,
        };
        if progress.stopped {
            break;
        }
        out.push(EdgeSensitivity {
            edge: name.to_string(),
            best: best_ends,
            baseline: baseline_ends,
        });
    }
    Ok(out)
}

/// Each `assumed` edge whose coefficient is a `low..high` range: `(name, low, high)`.
pub(super) fn ranged_edges(spec: &DecisionSpec) -> impl Iterator<Item = (&str, f64, f64)> {
    spec.causal
        .iter()
        .filter_map(|(name, e)| match (e.source, &e.coefficient) {
            (EdgeSource::Assumed, Some(RangeSpec::Range { low, high, .. })) => {
                Some((name.as_str(), *low, *high))
            }
            _ => None,
        })
}

/// `e`'s goal on every scenario with `edge` pinned at `value`; not loaded or saved.
fn pinned_score(
    input: &mut RunInput,
    prep: &Prepared,
    e: &Evaluated,
    (edge, value): (&str, f64),
    progress: &mut Progress,
) -> Result<Option<f64>, DecisionError> {
    let spec = input.spec;
    let pinned = BTreeMap::from([(edge.to_string(), value)]);
    let causal = CausalGraph::compile(spec, &input.external_coefficients, &pinned)?;
    let plan = prep.plan(spec, &causal, input.rows);
    let scenarios: Vec<u32> = (0..spec.scenarios).collect();
    let work = Work {
        ids: &[e.id],
        candidates: &[&e.candidate],
        scenarios: &scenarios,
        keep_detail: false,
        keyed: false,
        per_entity: false,
    };
    let scored = batches::run(input, &plan, &prep.fixed, &work, progress)?;
    let totals = &scored.first().expect("one candidate in, one out").totals;
    Ok(prep.goal.score(totals).value)
}

/// The baseline and the top candidates re-run on every scenario keeping detail, summarized:
/// candidate 0 is the baseline, then the top in order. Not loaded or saved (detail is
/// derived output), and `None` once out of wall time: never some candidates only.
fn detail_rows(
    input: &mut RunInput,
    prep: &Prepared,
    baseline: &Evaluated,
    top: &[&Evaluated],
    progress: &mut Progress,
) -> Result<Option<Vec<DetailRow>>, DecisionError> {
    if progress.stopped {
        return Ok(None);
    }
    let spec = input.spec;
    let plan = prep.plan(spec, &prep.causal, input.rows);
    let scenarios: Vec<u32> = (0..spec.scenarios).collect();
    let picked: Vec<&Evaluated> = std::iter::once(baseline)
        .chain(top.iter().copied())
        .collect();
    let ids: Vec<usize> = picked.iter().map(|e| e.id).collect();
    let candidates: Vec<&Candidate> = picked.iter().map(|e| &e.candidate).collect();
    let work = Work {
        ids: &ids,
        candidates: &candidates,
        scenarios: &scenarios,
        keep_detail: true,
        keyed: false,
        per_entity: false,
    };
    let scored = batches::run(input, &plan, &prep.fixed, &work, progress)?;
    if progress.stopped {
        return Ok(None);
    }
    let details: Vec<Detail> = scored
        .into_iter()
        .map(|s| s.detail.unwrap_or_default())
        .collect();
    Ok(Some(summarize_detail(
        spec,
        &input.entities,
        &details,
        &spec.quantiles,
    )))
}
