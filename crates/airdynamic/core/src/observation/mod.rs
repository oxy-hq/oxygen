//! L1, observation (design §11.2 step 4): what happened, as intervals, plus state, events and
//! the warehouse decision log.
//!
//! Per stage, in declaration order:
//! 1. two `semantic.rows` reads over `[from, to]`: the stage's C/M/A/R, its `group` and its
//!    targets' `actual` and `value_weight`; then its `auxiliary` measures, when it declares any;
//! 2. one `derive`, one `observe` and one `events` call, each over the whole stage;
//! 3. each observed row is validated against the settlement boundary (`AfterSettled` when
//!    after it and not `unsettled`), then against the window (`t ∈ [from, to]`), its target's
//!    support and its target's `value_weight` (positive when declared and fetched), each
//!    `InvalidRow` when not, and dropped with a finding when any fails. A non-positive weight
//!    is not kept in `weights` either;
//! 4. a valid row is counted (`Unsettled`, `Closed`, `Missing`: one finding per row, whether
//!    its version changed or not, so a run's checks describe its window), then dropped when
//!    its `obs_version` equals the prior one for its key (a re-run appends nothing), else kept with
//!    `observed_at = now_us`.
//!
//! A `first_seen` target keeps every version (§8.1). A changed version of a key whose
//! prior version was settled is flagged `MutatedFirstSeen`; settling (`unsettled` to anything)
//! is not a mutation. `earliest_changed` is the least `t` of the kept rows.
//!
//! **State** is long: one row per (target series, `t`, feature) of the stage's C/M/A/R and
//! derived measures, keyed `world|target|entity`. A text value is not state. A value bit-equal
//! to the prior one is not re-appended. A key the prior has keeps its first `available_at`;
//! a new key gets `min(now_us, step_start_utc(t + 1) + lag)` (§11.1), where `lag` is the largest
//! `available_lag` any producer declares for the feature (the latest, so the stored time never
//! claims an earlier availability than a declaration), else `now_us`.
//!
//! **Decisions** (`decisions.source: warehouse`) come from one more read at the grain of the
//! stage whose `action` lists `decisions.taken`, with that measure as the action id, one row per
//! target series of that stage. They are merged with the committed versions as the decision
//! writer merges them (`record_decisions`): only a changed `taken` is appended, flagged `mutated`.

use crate::batch::{
    DecisionBatch, EventBatch, FeatureId, ObservationBatch, SeriesKey, StateBatch, TargetId,
};
use crate::checks::settlement_issues;
use crate::dist::{Intervals, Support};
use crate::grain::{grain_of, step_start_utc_us};
use crate::ports::Ports;
use crate::ports::control::{CompiledWorld, ModuleBuild};
use crate::ports::module::{ModuleCall, ObservedRows, WorldContext, WorldParams, module_seed};
use crate::ports::semantic::{Column, RowQuery, StageRows};
use crate::ports::store::{Prior, Window};
use crate::prediction::plan_decisions;
use crate::rows::{Finding, FindingBatch};
use crate::run_error::RunError;
use crate::validate::obs_issues;
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode};
use oxy_airdynamic_wire::ids::obs_version;
use oxy_airdynamic_wire::world::{StageDef, TargetDef, WorldDef};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use uuid::Uuid;

mod builtin;
mod decisions;

pub use builtin::BuiltinModule;
use decisions::fetch_decisions;

/// The decision source L1 reads itself; any other is recorded through the writer.
const WAREHOUSE: &str = "warehouse";

/// One L1 step of a score run. `workspace_id` is the run's (the semantic reads need it).
#[derive(Debug, Clone, Copy)]
pub struct L1Call<'a> {
    pub workspace_id: Uuid,
    pub world: &'a CompiledWorld,
    pub build: &'a ModuleBuild,
    pub window: &'a Window,
    pub prior: &'a Prior,
    pub now_us: i64,
    /// The world's `params`, every module call's `cx.params` ([`world_params`](crate::ports::module::world_params)).
    pub params: &'a WorldParams,
}

/// What L1 adds to a score run (module doc).
#[derive(Debug, Clone, Default)]
pub struct L1Out {
    /// The new or changed versions, stamped `observed_at = now_us`.
    pub observations: ObservationBatch,
    pub state: StateBatch,
    pub events: EventBatch,
    /// The decision versions to append.
    pub decisions: DecisionBatch,
    /// Per (series, `t`), the target's `value_weight`, for every fetched row with a positive
    /// one (unchanged rows too, so a new prediction against a committed observation is
    /// weighted). A key with no positive weight is absent, and its score row's `value_weight`
    /// is `None`.
    pub weights: BTreeMap<(SeriesKey, i64), f64>,
    /// Per (series, `t`), the stage's `group` value, for every fetched row.
    pub groups: BTreeMap<(SeriesKey, i64), Arc<str>>,
    pub findings: FindingBatch,
    /// The least `t` of the kept observations; settling counts as a change.
    pub earliest_changed: Option<i64>,
}

/// Observes every stage of the world over the window (module doc). An inverted window reads
/// nothing and returns empty batches.
pub async fn observe(p: &Ports, c: &L1Call<'_>) -> Result<L1Out, RunError> {
    let mut out = L1Out::default();
    if c.window.to < c.window.from {
        return Ok(out);
    }
    let base = Baseline::of(c.prior);
    for stage in &c.world.def.stages {
        observe_stage(p, c, &base, stage, &mut out).await?;
    }
    if let Some(d) = c
        .world
        .def
        .decisions
        .as_ref()
        .filter(|d| d.source == WAREHOUSE)
    {
        let (rows, findings) = fetch_decisions(p, c, d).await?;
        out.findings.extend(findings);
        let live: Vec<usize> = (0..rows.len()).collect();
        let plan = plan_decisions(&c.prior.decisions, &rows, &live, c.now_us)?;
        out.decisions = plan.append;
        out.findings.extend(plan.findings);
    }
    Ok(out)
}

/// The prior's observations and state, indexed by logical key.
struct Baseline {
    /// (target, series, t) → the newest version and its kind.
    obs: BTreeMap<(TargetId, SeriesKey, i64), (i64, [u8; 16], CensorKind)>,
    /// (series, t, feature) → the value's bits and its `available_at`.
    state: BTreeMap<(SeriesKey, i64, FeatureId), (u64, i64)>,
}

impl Baseline {
    fn of(prior: &Prior) -> Self {
        let o = &prior.observations;
        // `prior.observations` holds exactly one row per key, its newest (the store contract).
        let obs = (0..o.len())
            .map(|i| {
                let key = (o.target[i].clone(), o.series[i].clone(), o.t[i]);
                (key, (o.observed_at[i], o.obs_version[i], o.kind[i]))
            })
            .collect();
        let s = &prior.state;
        let state = (0..s.len())
            .map(|i| {
                let key = (s.series[i].clone(), s.t[i], s.feature[i].clone());
                (key, (s.value[i].to_bits(), s.available_at[i]))
            })
            .collect();
        Self { obs, state }
    }
}

fn module_call<'a>(c: &L1Call<'a>, stage: &StageDef) -> ModuleCall<'a> {
    ModuleCall {
        def: &c.world.def,
        build: c.build,
        cx: WorldContext {
            params: c.params.clone(),
            stage: Arc::from(stage.name.as_str()),
            seed: module_seed(&c.world.def.name, &stage.name, c.window.to),
            settled_through: c.window.settled_through,
        },
    }
}

/// `measures` at the stage's grain over the window; no read for none.
async fn read(
    p: &Ports,
    c: &L1Call<'_>,
    stage: &StageDef,
    measures: BTreeSet<String>,
) -> Result<StageRows, RunError> {
    if measures.is_empty() {
        return Ok(StageRows::default());
    }
    let q = RowQuery {
        workspace_id: c.workspace_id,
        revision: c.world.revision.clone(),
        grain: stage.grain.clone(),
        measures: measures.into_iter().collect(),
        from: c.window.from,
        to: c.window.to,
    };
    let rows = p.semantic.rows(&q).await?;
    rows.check_shape()?;
    Ok(rows)
}

fn targets_of<'d>(def: &'d WorldDef, stage: &StageDef) -> Vec<&'d TargetDef> {
    def.targets
        .iter()
        .filter(|t| t.stage == stage.name)
        .collect()
}

/// The stage's C/M/A/R, its `group`, and its targets' `actual` and `value_weight`: L1's first
/// read of the stage, and the replay gate's.
pub fn main_measures(def: &WorldDef, stage: &StageDef) -> BTreeSet<String> {
    let mut m: BTreeSet<String> = [&stage.context, &stage.state, &stage.action, &stage.reward]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    m.extend(stage.group.iter().cloned());
    for t in targets_of(def, stage) {
        m.insert(t.actual.clone());
        m.extend(t.value_weight.iter().cloned());
    }
    m
}

async fn observe_stage(
    p: &Ports,
    c: &L1Call<'_>,
    base: &Baseline,
    stage: &StageDef,
    out: &mut L1Out,
) -> Result<(), RunError> {
    let def = &c.world.def;
    let main = read(p, c, stage, main_measures(def, stage)).await?;
    let aux = match stage.auxiliary.is_empty() {
        true => None,
        false => Some(read(p, c, stage, stage.auxiliary.iter().cloned().collect()).await?),
    };
    let call = module_call(c, stage);
    let rows = p.module.derive(&call, main).await?;
    rows.check_shape()?;
    let observed = p.module.observe(&call, &rows, aux.as_ref()).await?;
    let events = p.module.events(&call, &rows).await?;
    events.check_shape()?;
    push_events(&mut out.events, events);
    let sc = StageCtx { c, base, stage };
    let bad_weights = sc.keyed(&rows, out);
    sc.state(&rows, &mut out.state)?;
    sc.admit(&observed, &bad_weights, out)?;
    Ok(())
}

/// The features L1 writes as state for `stage`: its C/M/A/R and derived measures.
fn stage_features(s: &StageDef) -> impl Iterator<Item = &String> {
    [&s.context, &s.state, &s.action, &s.reward, &s.derived]
        .into_iter()
        .flatten()
}

/// Every feature any stage of the world declares: world state, which only L1 writes.
pub(crate) fn world_state_features(def: &WorldDef) -> BTreeSet<&str> {
    def.stages
        .iter()
        .flat_map(stage_features)
        .map(String::as_str)
        .collect()
}

fn push_events(out: &mut EventBatch, e: EventBatch) {
    out.event.extend(e.event);
    out.series.extend(e.series);
    out.t.extend(e.t);
    out.threshold.extend(e.threshold);
    out.lost_lo.extend(e.lost_lo);
    out.lost_hi.extend(e.lost_hi);
}

/// A numeric value: `F64` or `I64`, finite; null, text and non-finite are `None`.
fn num(c: &Column, i: usize) -> Option<f64> {
    let v = match c {
        Column::F64(v) => v.get(i).copied().flatten(),
        Column::I64(v) => v.get(i).copied().flatten().map(|x| x as f64),
        Column::Str(_) => None,
    };
    v.filter(|x| x.is_finite())
}

/// A text value: `Str`, or an `I64` written in decimal.
fn text(c: &Column, i: usize) -> Option<Arc<str>> {
    match c {
        Column::Str(v) => v.get(i).cloned().flatten(),
        Column::I64(v) => v
            .get(i)
            .copied()
            .flatten()
            .map(|x| Arc::from(x.to_string())),
        Column::F64(_) => None,
    }
}

fn row_finding(check: CheckCode, target: &TargetId, series: &SeriesKey, t: i64) -> Finding {
    Finding {
        check,
        target: Some(target.clone()),
        producer: None,
        series: Some(series.clone()),
        t: Some(t),
        count: 1,
        value: None,
    }
}

/// One stage's pass over its rows.
struct StageCtx<'a, 'c> {
    c: &'a L1Call<'c>,
    base: &'a Baseline,
    stage: &'a StageDef,
}

impl StageCtx<'_, '_> {
    fn world(&self) -> &str {
        &self.c.world.def.name
    }

    /// `weights` and `groups` for every fetched row of every target on the stage. A weight
    /// that is not positive is not kept: its key is returned, and its observation refused.
    fn keyed(&self, rows: &StageRows, out: &mut L1Out) -> BTreeSet<(SeriesKey, i64)> {
        let group = self.stage.group.as_ref().and_then(|g| rows.columns.get(g));
        let mut bad = BTreeSet::new();
        for t in targets_of(&self.c.world.def, self.stage) {
            let weight = t.value_weight.as_ref().and_then(|w| rows.columns.get(w));
            for i in 0..rows.t.len() {
                let key = (
                    SeriesKey::new(self.world(), &t.name, &rows.entity[i]),
                    rows.t[i],
                );
                match weight.and_then(|col| num(col, i)) {
                    Some(w) if w > 0.0 => {
                        out.weights.insert(key.clone(), w);
                    }
                    Some(_) => {
                        bad.insert(key.clone());
                    }
                    None => {}
                }
                if let Some(g) = group.and_then(|col| text(col, i)) {
                    out.groups.insert(key, g);
                }
            }
        }
        bad
    }

    /// The stage's state features present in `rows`, in declaration order, deduped.
    fn features<'r>(&self, rows: &'r StageRows) -> Vec<(FeatureId, &'r Column)> {
        let mut seen = BTreeSet::new();
        stage_features(self.stage)
            .filter(|name| seen.insert(name.as_str()))
            .filter_map(|name| Some((FeatureId::from(name.as_str()), rows.columns.get(name)?)))
            .collect()
    }

    /// When a value of `feature` at step `t`, first seen now, became available (module doc).
    fn first_available(&self, feature: &FeatureId, t: i64) -> Result<i64, RunError> {
        let lag = self
            .c
            .world
            .def
            .producers
            .iter()
            .filter_map(|p| p.available_lag.get(&*feature.0))
            .max();
        let Some(lag) = lag else {
            return Ok(self.c.now_us);
        };
        let g = grain_of(&self.stage.grain)?;
        let lag_us = i64::try_from(lag.as_micros()).unwrap_or(i64::MAX);
        let next = step_start_utc_us(&g, t.saturating_add(1));
        Ok(self.c.now_us.min(next.saturating_add(lag_us)))
    }

    /// Long state rows that are new or changed (module doc).
    fn state(&self, rows: &StageRows, out: &mut StateBatch) -> Result<(), RunError> {
        let features = self.features(rows);
        for t in targets_of(&self.c.world.def, self.stage) {
            for i in 0..rows.t.len() {
                let series = SeriesKey::new(self.world(), &t.name, &rows.entity[i]);
                for (f, col) in &features {
                    let Some(v) = num(col, i) else { continue };
                    let key = (series.clone(), rows.t[i], f.clone());
                    let available_at = match self.base.state.get(&key) {
                        Some(&(bits, _)) if bits == v.to_bits() => continue,
                        Some(&(_, first)) => first,
                        None => self.first_available(f, rows.t[i])?,
                    };
                    out.series.push(key.0);
                    out.t.push(key.1);
                    out.feature.push(key.2);
                    out.value.push(v);
                    out.available_at.push(available_at);
                }
            }
        }
        Ok(())
    }

    /// Validates, counts, version-checks and keeps the observed rows (module doc).
    fn admit(
        &self,
        o: &ObservedRows,
        bad_weights: &BTreeSet<(SeriesKey, i64)>,
        out: &mut L1Out,
    ) -> Result<(), RunError> {
        check_observed(o)?;
        let settled = settlement_issues(&o.t, &o.kind, self.c.window.settled_through)?;
        let gate = Gate {
            after: settled.iter().map(|r| r.row).collect(),
            dups: duplicates(o),
            bad_weights,
        };
        for i in 0..o.t.len() {
            if gate.dups[i] == Dup::Repeat {
                continue;
            }
            let series = SeriesKey::new(self.world(), &o.target[i].0, &o.entity[i]);
            if let Some(check) = self.refusal(o, i, &series, &gate)? {
                out.findings
                    .push(row_finding(check, &o.target[i], &series, o.t[i]));
                continue;
            }
            self.keep(o, i, series, out);
        }
        Ok(())
    }

    /// Why row `i` is refused, if it is: after `settled_through` and not `unsettled`
    /// (`AfterSettled`); a `t` outside the window, a conflicting duplicate, an undeclared target,
    /// a non-positive weight or a bad interval (`InvalidRow`).
    fn refusal(
        &self,
        o: &ObservedRows,
        i: usize,
        series: &SeriesKey,
        gate: &Gate<'_>,
    ) -> Result<Option<CheckCode>, RunError> {
        let w = self.c.window;
        if gate.after.contains(&(i as u32)) {
            return Ok(Some(CheckCode::AfterSettled));
        }
        let invalid = !(w.from <= o.t[i] && o.t[i] <= w.to)
            || gate.dups[i] == Dup::Conflict
            || gate.bad_weights.contains(&(series.clone(), o.t[i]));
        match self.target(&o.target[i]) {
            Some(t) if !invalid => valid_interval(t, o.lo[i], o.hi[i]),
            _ => Ok(Some(CheckCode::InvalidRow)),
        }
    }

    /// The stage's declared target named `name`.
    fn target(&self, name: &TargetId) -> Option<&TargetDef> {
        self.c
            .world
            .def
            .targets
            .iter()
            .find(|t| t.name == *name.0 && t.stage == self.stage.name)
    }

    /// Counts a valid row's kind, then keeps it unless its version is unchanged.
    fn keep(&self, o: &ObservedRows, i: usize, series: SeriesKey, out: &mut L1Out) {
        let (target, t, kind) = (&o.target[i], o.t[i], o.kind[i]);
        let counted = match kind {
            CensorKind::Unsettled => Some(CheckCode::Unsettled),
            CensorKind::Closed => Some(CheckCode::Closed),
            CensorKind::Missing => Some(CheckCode::Missing),
            _ => None,
        };
        if let Some(check) = counted {
            out.findings.push(row_finding(check, target, &series, t));
        }
        let version = obs_version(o.lo[i], o.hi[i], kind);
        let prior = self.base.obs.get(&(target.clone(), series.clone(), t));
        match prior {
            Some(&(_, v, _)) if v == version => return,
            Some(&(_, _, was)) if was != CensorKind::Unsettled && self.first_seen(target) => {
                let f = row_finding(CheckCode::MutatedFirstSeen, target, &series, t);
                out.findings.push(f);
            }
            _ => {}
        }
        let b = &mut out.observations;
        b.series.push(series);
        b.target.push(target.clone());
        b.t.push(t);
        b.lo.push(o.lo[i]);
        b.hi.push(o.hi[i]);
        b.kind.push(kind);
        b.obs_version.push(version);
        b.observed_at.push(self.c.now_us);
        out.earliest_changed = Some(out.earliest_changed.map_or(t, |e| e.min(t)));
    }

    fn first_seen(&self, target: &TargetId) -> bool {
        self.target(target).is_some_and(|t| t.first_seen)
    }
}

/// What `admit` refuses rows by, besides the row itself.
struct Gate<'a> {
    /// The rows after `settled_through` that are not `unsettled`.
    after: BTreeSet<u32>,
    dups: Vec<Dup>,
    /// The (series, `t`) whose fetched weight is not positive.
    bad_weights: &'a BTreeSet<(SeriesKey, i64)>,
}

/// A row's place among the rows of its (target, entity, t) key in one `observe` output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dup {
    /// The key's only row, or the first of bit-identical ones.
    Lone,
    /// A later row bit-identical to the first: collapsed into it, silently (a re-send).
    Repeat,
    /// The key's rows differ: every one is refused (`InvalidRow`), as the writer refuses rows
    /// that share a prediction id but differ.
    Conflict,
}

/// Each row's [`Dup`] place.
fn duplicates(o: &ObservedRows) -> Vec<Dup> {
    let bits = |i: usize| (o.lo[i].to_bits(), o.hi[i].to_bits(), o.kind[i] as u8);
    let mut keys: BTreeMap<(&TargetId, &Arc<str>, i64), Vec<usize>> = BTreeMap::new();
    for i in 0..o.t.len() {
        keys.entry((&o.target[i], &o.entity[i], o.t[i]))
            .or_default()
            .push(i);
    }
    let mut out = vec![Dup::Lone; o.t.len()];
    for rows in keys.values().filter(|r| r.len() > 1) {
        let same = rows.iter().all(|&i| bits(i) == bits(rows[0]));
        for &i in rows {
            out[i] = match same {
                true if i == rows[0] => Dup::Lone,
                true => Dup::Repeat,
                false => Dup::Conflict,
            };
        }
    }
    out
}

/// `InvalidRow` when the interval is NaN, inverted or outside the target's support.
fn valid_interval(t: &TargetDef, lo: f64, hi: f64) -> Result<Option<CheckCode>, RunError> {
    let support = Support {
        lo: t.support[0],
        hi: t.support[1],
    };
    let issues = obs_issues(
        &Intervals {
            lo: &[lo],
            hi: &[hi],
        },
        support,
    )?;
    Ok((!issues.is_empty()).then_some(CheckCode::InvalidRow))
}

fn check_observed(o: &ObservedRows) -> Result<(), RunError> {
    let n = o.t.len();
    let lens = [
        o.entity.len(),
        o.target.len(),
        o.lo.len(),
        o.hi.len(),
        o.kind.len(),
    ];
    match lens.into_iter().find(|&l| l != n) {
        Some(got) => {
            Err(crate::error::KernelError::shape("observe output (one per row)", n, got).into())
        }
        None => Ok(()),
    }
}
