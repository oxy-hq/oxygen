//! L3, scoring (design §11.2 step 6). [`score`] is pure: it reads the committed state, L1's
//! observations and L2's predictions, and returns the score rows, their per-level rows and the
//! entity-coverage findings.
//!
//! - **Observations** are `prior.observations` (one newest row per key) overlaid by
//!   `l1.observations` (this run's version) per (target, series, `t`). A `first_seen` target
//!   instead keeps its committed earliest settled version, `prior.first_settled` (any kind but
//!   `unsettled`), and the newest only while none is committed (§8.1; a settled L1
//!   row is then the first settled).
//! - **Predictions** are `prior.predictions` ⊕ `l2.predictions`, newest (`recorded_at`, L2 on a
//!   tie) per id.
//! - **What is scored**: a prediction with `t` in `[from, to]` whose observation is scoreable
//!   and that is stale by dependency (`Ctx::stale`): its own `prior.scored` entry is absent or
//!   names another observation or prediction version, or an observation it reads (a seasonal
//!   past, a `given:` occurrence key) changed in this run. Scoreable means
//!   any kind but `missing`/`closed` (§8.3; L1 counts those) and, on a `given:` target, an
//!   occurrence observation `> 0` (`lo > 0`) at the same entity and `t` (hurdle). Rows with
//!   `t` in `[obs_from, from)` are read only as `ref:seasonal_naive`'s past values: L1 fetched
//!   no weight or group for them, and no new version of them reached this run.
//! - **Rows**: a quantile row is scored over its distribution (PIT with `seed_for(id,
//!   obs_version)`, coverage, pinball, log score); a point-only row on its residual; an
//!   occurrence row (`prob`) on `residual = 1[occurred] − prob` where the interval decides the
//!   outcome (`lo > 0` occurred, `hi ≤ 0` not), else a `Missing` finding. `point` is the logged
//!   point, else the median (an occurrence row's is its `prob`); `y_ref` is ȳ (§8.3; on an
//!   occurrence row, `1[occurred]`).
//! - **References** and **entity coverage** (§8.6): the `refs` and `coverage` submodules.
//! - **Retractions**: a scored id (a prediction or a reference) whose own observation or one it
//!   reads changed, and that no longer gives a row, is superseded by a `closed` row with NULL
//!   metrics; the `retract` submodule lists the cases.

mod coverage;
mod emit;
mod predictions;
mod refs;
mod retract;

use emit::Head;

use crate::batch::{ObservationBatch, PredictionBatch, RunStamp, ScoreBatch, SeriesKey, TargetId};
use crate::error::KResult;
use crate::observation::L1Out;
use crate::ports::control::CompiledWorld;
use crate::ports::store::{Prior, ScoredVersion, Window};
use crate::prediction::L2Out;
use crate::rows::{FindingBatch, ScoreLevels};
use oxy_airdynamic_wire::codes::CensorKind;
use oxy_airdynamic_wire::world::{TargetDef, TargetKind};
use std::collections::{BTreeMap, BTreeSet};

/// §8.2's default level grid: the references' quantile levels.
pub const DEFAULT_LEVELS: [f64; 9] = [0.05, 0.10, 0.15, 0.25, 0.5, 0.75, 0.85, 0.90, 0.95];

/// One L3 step of a score run.
#[derive(Debug, Clone, Copy)]
pub struct L3Call<'a> {
    pub world: &'a CompiledWorld,
    pub prior: &'a Prior,
    pub l1: &'a L1Out,
    pub l2: &'a L2Out,
    pub stamp: &'a RunStamp,
    /// The run's window: which `t` are scored, and `settled_through`.
    pub window: &'a Window,
}

/// What L3 adds to a score run. `scores` is sorted by (target, series, `t`, prediction id),
/// `levels` by (prediction, metric, level); `findings` lists the coverage findings first.
#[derive(Debug, Clone)]
pub struct L3Out {
    pub scores: ScoreBatch,
    pub levels: ScoreLevels,
    pub findings: FindingBatch,
}

/// Scores the run (module doc). An inverted window scores nothing.
pub fn score(c: &L3Call) -> KResult<L3Out> {
    let mut out = L3Out {
        scores: ScoreBatch::empty(c.stamp.clone()),
        levels: ScoreLevels::default(),
        findings: FindingBatch::default(),
    };
    if c.window.to < c.window.from {
        return Ok(out);
    }
    let cx = Ctx::new(c);
    out.findings = coverage::findings(&cx)?;
    let mut rows = predictions::score_predictions(&cx, &mut out.findings)?;
    rows.extend(refs::score_references(&cx)?);
    rows.extend(retract::retractions(&cx)?);
    let (scores, levels) = emit::batches(rows, c.stamp.clone());
    out.scores = scores;
    out.levels = levels;
    Ok(out)
}

/// One merged observation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Obs {
    pub lo: f64,
    pub hi: f64,
    pub kind: CensorKind,
    pub version: [u8; 16],
    pub observed_at: i64,
}

impl Obs {
    /// ȳ (§8.3): `l` if `u = ∞`, `u` if `l = −∞`, else the midpoint.
    pub fn y_bar(&self) -> f64 {
        if self.hi == f64::INFINITY {
            self.lo
        } else if self.lo == f64::NEG_INFINITY {
            self.hi
        } else {
            (self.lo + self.hi) / 2.0
        }
    }

    /// Any kind but `missing` and `closed` (§8.3).
    pub(crate) fn counts(&self) -> bool {
        !matches!(self.kind, CensorKind::Missing | CensorKind::Closed)
    }
}

pub(crate) type ObsKey = (TargetId, SeriesKey, i64);

/// One merged prediction row: a batch and a row in it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PredRow<'a> {
    pub b: &'a PredictionBatch,
    pub i: usize,
}

/// The call plus its merged inputs.
pub(crate) struct Ctx<'a> {
    pub c: &'a L3Call<'a>,
    pub obs: BTreeMap<ObsKey, Obs>,
    /// Per id, its newest version.
    pub preds: BTreeMap<[u8; 16], PredRow<'a>>,
    /// The keys this run's L1 brought a new version of (L1 drops unchanged ones).
    pub changed: BTreeSet<ObsKey>,
    /// The ids whose newest version is this run's pull's (the pull drops unchanged ones).
    pub fresh: BTreeSet<[u8; 16]>,
}

impl<'a> Ctx<'a> {
    fn new(c: &'a L3Call<'a>) -> Self {
        let (preds, fresh) = merge_predictions(c);
        Self {
            c,
            obs: merge_observations(c),
            preds,
            changed: changed_keys(c),
            fresh,
        }
    }

    pub fn target(&self, name: &TargetId) -> Option<&'a TargetDef> {
        self.c.world.def.targets.iter().find(|t| *t.name == *name.0)
    }

    pub fn in_window(&self, t: i64) -> bool {
        self.c.window.from <= t && t <= self.c.window.to
    }

    /// The scoreable observation at `key` (module doc), if any.
    pub fn scoreable(&self, key: &ObsKey) -> Option<&Obs> {
        let o = self.obs.get(key).filter(|o| o.counts())?;
        let target = self.target(&key.0)?;
        match &target.given {
            None => Some(o),
            Some(given) => self.occurred(target, given, key).then_some(o),
        }
    }

    /// The `given:` occurrence target's observation at the same entity and `t` is `> 0`.
    pub(crate) fn occurred(&self, target: &TargetDef, given: &str, key: &ObsKey) -> bool {
        self.occurrence_key(target, given, key)
            .and_then(|occ| self.obs.get(&occ))
            .is_some_and(|o| o.counts() && o.lo > 0.0)
    }

    /// The `given:` occurrence target's key at `key`'s entity and `t`.
    pub(crate) fn occurrence_key(
        &self,
        target: &TargetDef,
        given: &str,
        key: &ObsKey,
    ) -> Option<ObsKey> {
        let world = &self.c.world.def.name;
        let prefix = format!("{world}|{}|", target.name);
        let entity = key.1.0.strip_prefix(prefix.as_str())?;
        Some((
            TargetId::from(given),
            SeriesKey::new(world, given, entity),
            key.2,
        ))
    }

    /// Staleness by dependency: the score of `head` against `obs` at `key` is due when any
    /// version it reads changed, not only its observation's.
    /// - Its own: `prior.scored[id]` is absent, or names another `obs_version` or another
    ///   prediction version (`pred_recorded_at`): a changed re-send is a new version under the
    ///   same id (design §11.1), and it re-scores.
    /// - A version this run's pull brought (`fresh`) is new even when its `recorded_at` ties the
    ///   scored one (a frozen clock): the pull appends only changed rows.
    /// - A seasonal reference (`season` set) reads `y(t − season)`: due when this run's L1
    ///   brought a new version of that key.
    /// - A `given:` row reads its occurrence key (the hurdle): due when L1 brought a new
    ///   version of it.
    pub fn stale(&self, head: &Head, key: &ObsKey, obs: &Obs, season: Option<u32>) -> bool {
        let now = ScoredVersion {
            obs_version: obs.version,
            pred_recorded_at: head.pred_recorded_at,
        };
        self.c.prior.scored.get(&head.id) != Some(&now)
            || self.fresh.contains(&head.id)
            || self.deps_changed(key, season)
    }

    /// This run's L1 brought a new version of the key or of one it reads (see [`Ctx::stale`]).
    pub fn touched(&self, key: &ObsKey, season: Option<u32>) -> bool {
        self.changed.contains(key) || self.deps_changed(key, season)
    }

    /// L1 brought a new version of `y(t − season)` (with `season` set) or of the `given:`
    /// occurrence key.
    fn deps_changed(&self, key: &ObsKey, season: Option<u32>) -> bool {
        let past = season
            .and_then(|s| key.2.checked_sub(i64::from(s)))
            .map(|t| (key.0.clone(), key.1.clone(), t));
        let occ = self.target(&key.0).and_then(|t| {
            let given = t.given.as_deref()?;
            self.occurrence_key(t, given, key)
        });
        [past, occ]
            .into_iter()
            .flatten()
            .any(|k| self.changed.contains(&k))
    }

    /// Every scoreable observation of `target` in the window, in (series, `t`) order.
    pub fn scoreable_of(&self, target: &TargetDef) -> Vec<(ObsKey, Obs)> {
        self.obs
            .keys()
            .filter(|k| *k.0.0 == *target.name && self.in_window(k.2))
            .filter_map(|k| self.scoreable(k).map(|o| (k.clone(), *o)))
            .collect()
    }
}

fn first_seen_targets<'a>(c: &L3Call<'a>) -> Vec<&'a str> {
    c.world
        .def
        .targets
        .iter()
        .filter(|t| t.first_seen)
        .map(|t| t.name.as_str())
        .collect()
}

fn changed_keys(c: &L3Call) -> BTreeSet<ObsKey> {
    let o = &c.l1.observations;
    (0..o.len())
        .map(|i| (o.target[i].clone(), o.series[i].clone(), o.t[i]))
        .collect()
}

/// One `Obs` per key of `b` (each batch holds one row per key).
fn obs_by_key(b: &ObservationBatch) -> BTreeMap<ObsKey, Obs> {
    (0..b.len())
        .map(|i| {
            let key = (b.target[i].clone(), b.series[i].clone(), b.t[i]);
            let o = Obs {
                lo: b.lo[i],
                hi: b.hi[i],
                kind: b.kind[i],
                version: b.obs_version[i],
                observed_at: b.observed_at[i],
            };
            (key, o)
        })
        .collect()
}

/// Per key (module doc): L1's row is this run's version and replaces the committed newest; a
/// `first_seen` key with a committed settled version scores `prior.first_settled`'s row
/// instead. Each row's role comes from its field, never from a comparison of times.
///
/// A known, rare cost: when runs stall over a window (no advance) while the source keeps
/// restating a `first_seen` key, each run keeps the restated version as changed and re-scores
/// the key against the same first settled row, writing one redundant score row per run per
/// such key until the stall ends. The dedupe keeps the result correct.
fn merge_observations(c: &L3Call) -> BTreeMap<ObsKey, Obs> {
    let first_seen = first_seen_targets(c);
    let first_settled = obs_by_key(&c.prior.first_settled);
    let mut newest = obs_by_key(&c.prior.observations);
    newest.extend(obs_by_key(&c.l1.observations));
    newest
        .into_iter()
        .map(|(key, o)| {
            let first = first_seen
                .contains(&&*key.0.0)
                .then(|| first_settled.get(&key).copied())
                .flatten();
            (key.clone(), first.unwrap_or(o))
        })
        .collect()
}

/// Merged predictions by id.
type Merged<'a> = BTreeMap<[u8; 16], PredRow<'a>>;

/// Newest version per id: `recorded_at`, then L2 over the prior; and the ids whose newest
/// version is L2's.
fn merge_predictions<'a>(c: &'a L3Call<'a>) -> (Merged<'a>, BTreeSet<[u8; 16]>) {
    let mut best: BTreeMap<[u8; 16], ((i64, u8), PredRow<'a>)> = BTreeMap::new();
    let sources = [(0u8, &c.prior.predictions), (1u8, &c.l2.predictions)];
    for (rank, batches) in sources {
        for b in batches.iter() {
            for i in 0..b.len() {
                let order = (b.recorded_at[i], rank);
                match best.get(&b.id[i]) {
                    Some((kept, _)) if *kept > order => {}
                    _ => {
                        best.insert(b.id[i], (order, PredRow { b, i }));
                    }
                }
            }
        }
    }
    let fresh = best
        .iter()
        .filter(|(_, ((_, rank), _))| *rank == 1)
        .map(|(id, _)| *id)
        .collect();
    (
        best.into_iter().map(|(id, (_, r))| (id, r)).collect(),
        fresh,
    )
}

/// A quantity target (the references and the hurdle read quantities only).
pub(crate) fn is_quantity(t: &TargetDef) -> bool {
    t.kind == TargetKind::Quantity
}
