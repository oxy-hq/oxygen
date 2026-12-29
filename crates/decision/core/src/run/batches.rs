//! Running candidates × scenarios through the step loop in batches of bounded size.
//!
//! A batch holds whole candidates (all the work's scenarios) while one candidate fits in
//! `max_rows_per_batch`; otherwise each candidate runs alone, its scenarios split. Each
//! batch reads only its own scenarios' inputs (drawn again only when the scenarios change:
//! [`BaseInputs`]) and samples only their coefficients; both are keyed by scenario id, so
//! the split never changes a number the engine draws. A module's own draws
//! (`batch.random(row)`) are keyed by entity and scenario too
//! ([`crate::seed::module_stream`]), so neither does a module's (review M3).
//!
//! Every batch asks the run's hooks to stop before each step. A keyed batch (the search's,
//! or `evaluate`'s) is first looked up by its [`BatchKey`] and, once run, saved under it; a
//! batch that keeps detail is neither loaded nor saved (detail is derived output, not a
//! checkpoint), so a resume recomputes it.
//!
//! **Floor counts** (`crate::causal`): a scoring batch's floored row-steps ride its saved
//! totals under [`FLOOR_HITS_PREFIX`] keys, are taken back out of every batch, run or
//! loaded, before its totals are scored, and add up in [`Progress::floor_hits`]. A
//! sensitivity or detail re-run's are not counted: they repeat candidates already scored.

use std::collections::{BTreeMap, BTreeSet};

use super::prepare::{Held, HeldValues};
use super::{Partial, RunInput};
use crate::DecisionError;
use crate::causal::FloorHits;
use crate::frame::{BatchShape, Frame};
use crate::hooks::{BatchKey, BatchTotals, FLOOR_HITS_PREFIX, LevelKey, LevelTotals, Stop};
use crate::inputs::{InputError, materialize};
use crate::metrics::Totals;
use crate::module::ModuleError;
use crate::search::Candidate;
use crate::spec::DecisionSpec;
use crate::step::{
    BatchInput, BatchOutcome, BatchRun, Detail, StepPlan, StepRecord, run_batch_until,
};

/// Candidates (each complete) to run on `scenarios`, each with the id an error names: the
/// position in `evaluate`'s results, the search's id in `optimize` (the baseline is 0).
pub(super) struct Work<'w> {
    pub ids: &'w [usize],
    pub candidates: &'w [&'w Candidate],
    pub scenarios: &'w [u32],
    pub keep_detail: bool,
    /// Scoring work: load and save each batch by its key (unless it keeps detail) and count
    /// it in `batches_done`. The search's batches and `evaluate`'s; not a sensitivity
    /// re-run's (an edge pinned, so not the candidate's own totals).
    pub keyed: bool,
    /// Keep each entity's totals ([`Scored::entities`]): this work is one level of a
    /// per-entity search, one candidate, loaded and saved by its own key ([`LevelKey`]) and
    /// not counted in `batches_done`.
    pub level: Option<Level<'w>>,
}

/// A level of a per-entity search, and the metrics its ascent ranks on: what is stored.
#[derive(Clone, Copy)]
pub(super) struct Level<'w> {
    pub index: usize,
    pub metrics: &'w BTreeSet<&'w str>,
}

/// How far a run's batches have come, and what one hands the next: one per run.
#[derive(Default)]
pub(super) struct Progress {
    /// Scoring batches (`Work::keyed`) finished, run or loaded, saved or not.
    pub batches_done: usize,
    /// Out of wall time: the batch in flight was abandoned and no batch runs after it.
    pub stopped: bool,
    /// Per `multiply` causal edge, the row-steps its factor was floored at 0 over the
    /// scoring batches finished, run or loaded (non-zero only).
    pub floor_hits: BTreeMap<String, u64>,
    base: BaseInputs,
}

/// The input paths of the last scenarios simulated, which the next batch usually reads too: a
/// search's next candidates, a per-entity level, an edge's re-run (DE-29). A run fixes its
/// seed, sources, entities and steps, so the scenario ids are the whole key. One slot: a
/// candidate split over its scenarios never holds more paths than one batch reads.
#[derive(Default)]
struct BaseInputs {
    scenarios: Vec<u32>,
    /// `None` until drawn for `scenarios`.
    paths: Option<BTreeMap<String, Vec<Vec<f64>>>>,
}

impl BaseInputs {
    fn of(
        &mut self,
        input: &RunInput,
        scenarios: &[u32],
    ) -> Result<&BTreeMap<String, Vec<Vec<f64>>>, InputError> {
        if self.scenarios != scenarios {
            // Dropped before the next are drawn, so two slices are never held at once.
            self.paths = None;
            self.scenarios = scenarios.to_vec();
        }
        let paths = match self.paths.take() {
            Some(paths) => paths,
            None => {
                let (steps, seed) = (input.spec.horizon.length, input.spec.seed);
                materialize(&input.inputs, &input.entities, scenarios, steps, seed)?
            }
        };
        Ok(self.paths.insert(paths))
    }
}

impl Progress {
    fn count_floors(&mut self, hits: BTreeMap<String, u64>) {
        for (edge, n) in hits {
            *self.floor_hits.entry(edge).or_insert(0) += n;
        }
    }

    pub fn partial(&self) -> Option<Partial> {
        self.stopped.then_some(Partial {
            reason: Stop::WallTime,
            batches_done: self.batches_done,
        })
    }
}

/// One candidate's result: its totals and, when kept, its detail with rows
/// `scenario index × entities + entity`.
#[derive(Default)]
pub(super) struct Scored {
    pub totals: Totals,
    pub detail: Option<Detail>,
    /// Per entity (the run's order), its own totals, when [`Work::level`]. A level that was
    /// loaded has these alone (no `totals`), and only [`Level::metrics`].
    pub entities: Vec<Totals>,
}

/// One [`Scored`] per candidate of `work`, in order. Once `progress` says stopped, the
/// rest are left as they are (empty, or the scenarios that finished).
pub(super) fn run(
    input: &mut RunInput,
    plan: &StepPlan,
    held: &[Held],
    work: &Work,
    progress: &mut Progress,
) -> Result<Vec<Scored>, DecisionError> {
    let entities = input.entities.len();
    let cap = input.budgets.max_rows_per_batch.max(1);
    let per_candidate = work.scenarios.len().saturating_mul(entities);
    if per_candidate == 0 {
        return Ok(work.candidates.iter().map(|_| Scored::default()).collect());
    }
    let mut out = Vec::with_capacity(work.candidates.len());
    let mut ctx = Ctx {
        input,
        plan,
        held,
        work,
        progress,
    };
    if per_candidate <= cap {
        let k = cap / per_candidate;
        for one in work.ids.chunks(k).zip(work.candidates.chunks(k)) {
            match batch(&mut ctx, one, work.scenarios)? {
                Some(scored) => out.extend(scored),
                None => break,
            }
        }
    } else {
        let per_batch = (cap / entities).max(1);
        for (id, c) in work.ids.iter().zip(work.candidates) {
            let (whole, stopped) = split_candidate(&mut ctx, (*id, *c), per_batch)?;
            out.push(whole);
            if stopped {
                break;
            }
        }
    }
    out.resize_with(work.candidates.len(), Scored::default);
    Ok(out)
}

/// One candidate whose scenarios do not fit one batch, scored `per_batch` scenarios at a
/// time and joined. `true` when the run stopped part way: the scenarios that finished.
fn split_candidate(
    ctx: &mut Ctx,
    (id, c): (usize, &Candidate),
    per_batch: usize,
) -> Result<(Scored, bool), DecisionError> {
    let mut whole = Scored::default();
    for scenarios in ctx.work.scenarios.chunks(per_batch) {
        let Some(part) = batch(ctx, (&[id], &[c]), scenarios)? else {
            return Ok((whole, true));
        };
        let part = part.into_iter().next().expect("one candidate in, one out");
        whole.totals.extend(part.totals);
        whole.entities.resize_with(part.entities.len(), Totals::new);
        for (all, more) in whole.entities.iter_mut().zip(part.entities) {
            all.extend(more);
        }
        whole.detail = append(ctx.plan.spec, whole.detail, part.detail)?;
    }
    Ok((whole, false))
}

/// What every batch of one [`run`] shares.
struct Ctx<'c, 'i> {
    input: &'c mut RunInput<'i>,
    plan: &'c StepPlan<'c>,
    held: &'c [Held],
    work: &'c Work<'c>,
    progress: &'c mut Progress,
}

/// One step-loop batch, loaded or run; its totals and detail split back per candidate.
/// `None` once out of wall time.
fn batch(
    ctx: &mut Ctx,
    (ids, candidates): (&[usize], &[&Candidate]),
    scenarios: &[u32],
) -> Result<Option<Vec<Scored>>, DecisionError> {
    if ctx.progress.stopped {
        return Ok(None);
    }
    // Detail is derived output, not a checkpoint: a batch that keeps it is neither loaded
    // nor saved, and a resume recomputes it.
    let key = (ctx.work.keyed && !ctx.work.keep_detail).then(|| BatchKey {
        candidates: ids.to_vec(),
        scenarios: scenarios.to_vec(),
    });
    if let Some(finished) = finished_earlier(ctx, key.as_ref(), scenarios) {
        return Ok(Some(finished));
    }
    let Some(out) = simulate(ctx, (ids, candidates), scenarios)? else {
        ctx.progress.stopped = true;
        return Ok(None);
    };
    let mut totals: BatchTotals = (out.totals.0.into_iter())
        .map(|(c, t)| (ids[c], t))
        .collect();
    put_floor_hits(&mut totals, out.floor_hits, ids);
    if let Some(key) = &key {
        (ctx.input.hooks.save(key, &totals)).map_err(DecisionError::Hook)?;
    }
    if let (Some(level), Some(entities)) = (ctx.work.level, out.entity_totals.first()) {
        let (key, kept) = (level.key(scenarios), level.pack(entities, scenarios));
        (ctx.input.hooks.save_level(&key, &kept)).map_err(DecisionError::Hook)?;
    }
    let hits = take_floor_hits(&mut totals);
    if ctx.work.keyed {
        ctx.progress.batches_done += 1;
        ctx.progress.count_floors(hits);
    }
    let rows = scenarios.len() * ctx.input.entities.len();
    let mut per_entity = out.entity_totals.into_iter();
    Ok(Some(
        (0..candidates.len())
            .map(|c| Scored {
                totals: totals.remove(&ids[c]).unwrap_or_default(),
                detail: out.detail.as_ref().map(|d| slice(d, c * rows, rows)),
                entities: per_entity.next().unwrap_or_default(),
            })
            .collect(),
    ))
}

/// The batch as an earlier attempt finished it: a scoring batch by its `key`, a level by its
/// own. `None` when it has neither, or is not stored whole.
fn finished_earlier(
    ctx: &mut Ctx,
    key: Option<&BatchKey>,
    scenarios: &[u32],
) -> Option<Vec<Scored>> {
    if let Some(level) = ctx.work.level {
        let stored = ctx.input.hooks.load_level(&level.key(scenarios))?;
        let entities = level.unpack(&stored, scenarios, ctx.input.entities.len())?;
        return Some(vec![Scored {
            entities,
            ..Scored::default()
        }]);
    }
    let key = key?;
    let mut stored = ctx.input.hooks.load(key)?;
    let hits = take_floor_hits(&mut stored);
    let scored = loaded(stored, key)?;
    ctx.progress.batches_done += 1;
    ctx.progress.count_floors(hits);
    Some(scored)
}

impl Level<'_> {
    fn key(&self, scenarios: &[u32]) -> LevelKey {
        LevelKey {
            level: self.index,
            scenarios: scenarios.to_vec(),
        }
    }

    /// `entities`' totals as they are stored: this level's metrics only.
    fn pack(&self, entities: &[Totals], scenarios: &[u32]) -> LevelTotals {
        let per_entity = |s: &u32, metric: &str| {
            (entities.iter())
                .filter_map(|totals| totals.get(s)?.get(metric).copied())
                .collect()
        };
        (scenarios.iter())
            .map(|s| {
                let metrics = self.metrics.iter();
                let packed = metrics.map(|m| (m.to_string(), per_entity(s, m)));
                (*s, packed.collect())
            })
            .collect()
    }

    /// [`Self::pack`] undone, for `entities` entities; `None` when a scenario, a metric or
    /// an entity is missing (the batch is run again).
    fn unpack(
        &self,
        stored: &LevelTotals,
        scenarios: &[u32],
        entities: usize,
    ) -> Option<Vec<Totals>> {
        let mut out = vec![Totals::new(); entities];
        for s in scenarios {
            let metrics = stored.get(s)?;
            for metric in self.metrics {
                let values = metrics.get(*metric).filter(|v| v.len() == entities)?;
                for (totals, v) in out.iter_mut().zip(values) {
                    let at = totals.entry(*s).or_default();
                    at.insert(metric.to_string(), *v);
                }
            }
        }
        Some(out)
    }
}

/// One `run_batch_until` call, its errors naming the run's candidate ids.
fn simulate(
    ctx: &mut Ctx,
    (ids, candidates): (&[usize], &[&Candidate]),
    scenarios: &[u32],
) -> Result<Option<BatchOutcome>, DecisionError> {
    let (input, plan) = (&mut *ctx.input, ctx.plan);
    let spec = plan.spec;
    let shape = BatchShape {
        candidates: candidates.len(),
        scenarios: scenarios.len(),
        entities: input.entities.len(),
    };
    let base = ctx.progress.base.of(input, scenarios)?;
    let coefficients = plan.causal.sample(spec.seed, scenarios);
    let run = BatchRun {
        shape,
        parameters: parameters(spec, shape, candidates, ctx.held),
        scenarios: scenarios.to_vec(),
        per_entity_totals: ctx.work.level.is_some(),
    };
    let (module, hooks) = (&mut *input.module, &*input.hooks);
    let (initial, entities) = (&input.initial, &input.entities);
    let batch = BatchInput {
        initial,
        entities,
        base_inputs: base,
        coefficients: &coefficients,
        batch: &run,
        keep_detail: ctx.work.keep_detail,
    };
    run_batch_until(plan, module, &batch, hooks).map_err(|e| renumber(e, ids))
}

/// Each pair's floor counts into its totals, under [`FLOOR_HITS_PREFIX`] keys, by the run's
/// candidate ids.
fn put_floor_hits(totals: &mut BatchTotals, hits: FloorHits, ids: &[usize]) {
    for (c, per_scenario) in hits {
        let candidate = totals.entry(ids[c]).or_default();
        for (s, edges) in per_scenario {
            let pair = candidate.entry(s).or_default();
            for (edge, n) in edges {
                pair.insert(format!("{FLOOR_HITS_PREFIX}{edge}"), n as f64);
            }
        }
    }
}

/// Remove every floor count from `totals`, summed per edge.
fn take_floor_hits(totals: &mut BatchTotals) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for pair in totals.values_mut().flat_map(BTreeMap::values_mut) {
        pair.retain(|key, n| match key.strip_prefix(FLOOR_HITS_PREFIX) {
            Some(edge) => {
                *out.entry(edge.to_string()).or_insert(0) += *n as u64;
                false
            }
            None => true,
        });
    }
    out
}

/// `key`'s candidates, in order, each on exactly `key`'s scenarios; `None` when a pair is
/// missing (the batch is run again).
fn loaded(mut stored: BatchTotals, key: &BatchKey) -> Option<Vec<Scored>> {
    (key.candidates.iter())
        .map(|id| {
            let mut all = stored.remove(id)?;
            let totals = (key.scenarios.iter())
                .map(|&s| Some((s, all.remove(&s)?)))
                .collect::<Option<Totals>>()?;
            Some(Scored {
                totals,
                detail: None,
                entities: Vec::new(),
            })
        })
        .collect()
}

/// A step-loop error names the candidate's index in its batch; name the run's id instead.
fn renumber(mut e: DecisionError, ids: &[usize]) -> DecisionError {
    if let DecisionError::NonFinite { candidate, .. }
    | DecisionError::NotIntegral { candidate, .. }
    | DecisionError::Schedule { candidate, .. }
    | DecisionError::ModuleAt { candidate, .. } = &mut e
    {
        *candidate = ids[*candidate];
    }
    e
}

/// Every parameter on every row: the candidate's value, unless a held row sets the row's
/// entity (a later held row of the same pair wins). The held rows are resolved once, then
/// each column is one pass in row order (candidate, scenario, entity), so the cost is
/// linear in rows plus held rows, not their product (DE-05).
pub(super) fn parameters(
    spec: &DecisionSpec,
    shape: BatchShape,
    candidates: &[&Candidate],
    held: &[Held],
) -> Frame {
    let values = HeldValues::resolve(held, shape.entities);
    let mut f = Frame::new(shape.rows());
    for name in spec.parameters.keys() {
        let by_entity = values.column(name);
        let mut col = Vec::with_capacity(shape.rows());
        for c in &candidates[..shape.candidates] {
            let own = c[name];
            for _ in 0..shape.scenarios {
                match by_entity {
                    Some(e) => col.extend(e.iter().map(|v| v.unwrap_or(own))),
                    None => col.extend(std::iter::repeat_n(own, shape.entities)),
                }
            }
        }
        f.insert(name, col).expect("one value per row");
    }
    f
}

/// Rows `start..start + len` of every frame of every step.
fn slice(d: &Detail, start: usize, len: usize) -> Detail {
    let rows = |f: &Frame| {
        let mut out = Frame::new(len);
        for name in f.names() {
            let col = f.get(name).unwrap_or_default();
            (out.insert(name, col[start..start + len].to_vec())).expect("one value per row");
        }
        out
    };
    Detail {
        steps: (d.steps.iter())
            .map(|s| StepRecord {
                t: s.t,
                state_before: rows(&s.state_before),
                inputs: rows(&s.inputs),
                actions: rows(&s.actions),
                outputs: rows(&s.outputs),
                state_after: rows(&s.state_after),
            })
            .collect(),
    }
}

/// `part`'s rows after `whole`'s, step by step: the next scenarios of one candidate.
/// A column only one side has (a policy that returned it for some scenarios and not
/// others) is refused rather than dropped.
fn append(
    spec: &DecisionSpec,
    whole: Option<Detail>,
    part: Option<Detail>,
) -> Result<Option<Detail>, DecisionError> {
    let (whole, part) = match (whole, part) {
        (Some(w), Some(p)) => (w, p),
        (w, p) => return Ok(w.or(p)),
    };
    let steps = (whole.steps.into_iter())
        .zip(part.steps)
        .map(|(a, b)| {
            let join = |x: &Frame, y: &Frame| concat(x, y).map_err(|c| uneven(spec, a.t, &c));
            Ok(StepRecord {
                t: a.t,
                state_before: join(&a.state_before, &b.state_before)?,
                inputs: join(&a.inputs, &b.inputs)?,
                actions: join(&a.actions, &b.actions)?,
                outputs: join(&a.outputs, &b.outputs)?,
                state_after: join(&a.state_after, &b.state_after)?,
            })
        })
        .collect::<Result<_, DecisionError>>()?;
    Ok(Some(Detail { steps }))
}

fn uneven(spec: &DecisionSpec, t: usize, column: &str) -> DecisionError {
    let exports: Vec<&str> = spec.policies.iter().map(|p| p.export.as_str()).collect();
    DecisionError::Module(ModuleError {
        export: exports.join(", "),
        t,
        why: format!("returned column `{column}` for some scenarios and not others"),
        row: None,
    })
}

/// `b`'s rows under `a`'s; `Err` names a column only one of them has.
fn concat(a: &Frame, b: &Frame) -> Result<Frame, String> {
    if let Some(odd) =
        (a.names().find(|n| b.get(n).is_none())).or_else(|| b.names().find(|n| a.get(n).is_none()))
    {
        return Err(odd.to_string());
    }
    let mut out = Frame::new(a.len() + b.len());
    for name in a.names() {
        let col = [
            a.get(name).unwrap_or_default(),
            b.get(name).unwrap_or_default(),
        ]
        .concat();
        out.insert(name, col).expect("one value per row");
    }
    Ok(out)
}
