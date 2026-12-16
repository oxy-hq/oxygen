//! The reference pseudo-producers (design §8.6): `ref:zero` and `ref:seasonal_naive`, one row per
//! scoreable observation of a quantity target in the window, over [`DEFAULT_LEVELS`].
//!
//! A reference row has no distribution (never PIT, log score or coverage, §8.6), so it carries
//! its residual against the reference value and pinball at each default level. Its id is the
//! wire `prediction_id` of its key, with `issued_at` the target step's start, so the same
//! `prior.scored` rule rescores it. `ref:zero` is skipped on a target whose support excludes
//! 0; `ref:seasonal_naive` is skipped where the value one season back is unknown, `missing` or
//! `closed`, non-finite or outside the support.

use super::emit::{Head, Row};
use super::{Ctx, DEFAULT_LEVELS, Obs, ObsKey, is_quantity};
use crate::batch::ModelRef;
use crate::dist::{DistsBuf, Intervals, Support};
use crate::error::KResult;
use crate::grain::{grain_of, step_start_utc_us};
use crate::reference::{RefKind, reference_dists};
use crate::score::{interval_residual, pinball};
use oxy_airdynamic_wire::codes::LevelMetric;
use oxy_airdynamic_wire::ids::{PredictionKey, prediction_id};
use oxy_airdynamic_wire::world::{ReferenceKind, TargetDef};
use std::sync::Arc;

const VERSION: &str = "1";
const CONFIG_HASH: &str = "";

fn family(kind: ReferenceKind) -> &'static str {
    match kind {
        ReferenceKind::Zero => "ref:zero",
        ReferenceKind::SeasonalNaive => "ref:seasonal_naive",
    }
}

/// Every declared reference over every quantity target.
pub(super) fn score_references(cx: &Ctx) -> KResult<Vec<Row>> {
    let mut rows = Vec::new();
    for target in cx.c.world.def.targets.iter().filter(|t| is_quantity(t)) {
        let due = cx.scoreable_of(target);
        for &kind in &cx.c.world.def.scoring.references {
            rows.extend(reference_rows(cx, target, kind, &due)?);
        }
    }
    Ok(rows)
}

fn support(t: &TargetDef) -> Support {
    Support {
        lo: t.support[0],
        hi: t.support[1],
    }
}

/// One reference's rows over `target`'s scoreable observations.
fn reference_rows(
    cx: &Ctx,
    target: &TargetDef,
    kind: ReferenceKind,
    due: &[(ObsKey, Obs)],
) -> KResult<Vec<Row>> {
    let s = support(target);
    if kind == ReferenceKind::Zero && !(s.lo <= 0.0 && 0.0 <= s.hi) {
        return Ok(Vec::new());
    }
    let Some(stage) =
        cx.c.world
            .def
            .stages
            .iter()
            .find(|st| st.name == target.stage)
    else {
        return Ok(Vec::new());
    };
    let grain = grain_of(&stage.grain)?;
    let season = stage
        .season
        .filter(|_| kind == ReferenceKind::SeasonalNaive);
    let heads: Vec<(Head, Obs)> = due
        .iter()
        .map(|(key, o)| {
            (
                key,
                head(cx, kind, key, step_start_utc_us(&grain, key.2)),
                *o,
            )
        })
        .filter(|(key, h, o)| cx.stale(h, key, o, season))
        .map(|(_, h, o)| (h, o))
        .collect();
    let past: Vec<Option<f64>> = heads
        .iter()
        .map(|(h, _)| {
            past_value(
                cx,
                kind,
                stage.season,
                &(h.target.clone(), h.series.clone(), h.t),
            )
        })
        .collect();
    let ref_kind = match kind {
        ReferenceKind::Zero => RefKind::Zero,
        ReferenceKind::SeasonalNaive => RefKind::SeasonalNaive,
    };
    let (buf, ok) = reference_dists(ref_kind, &past, &DEFAULT_LEVELS, s)?;
    let k = DEFAULT_LEVELS.len();
    let kept: Vec<(Head, Obs, f64)> = heads
        .into_iter()
        .enumerate()
        .filter(|(n, _)| ok[*n])
        .map(|(n, (h, o))| (h, o, buf.values[n * k]))
        .collect();
    rows_over(cx, kept, s)
}

/// Each head scored against its reference value `v` (every quantile at `v`): the residual and
/// pinball at each default level.
fn rows_over(cx: &Ctx, kept: Vec<(Head, Obs, f64)>, support: Support) -> KResult<Vec<Row>> {
    let k = DEFAULT_LEVELS.len();
    let points: Vec<f64> = kept.iter().map(|r| r.2).collect();
    let d = DistsBuf {
        levels: DEFAULT_LEVELS.to_vec(),
        values: points
            .iter()
            .flat_map(|&v| [v; DEFAULT_LEVELS.len()])
            .collect(),
        support,
    };
    let lo: Vec<f64> = kept.iter().map(|r| r.1.lo).collect();
    let hi: Vec<f64> = kept.iter().map(|r| r.1.hi).collect();
    let obs = Intervals { lo: &lo, hi: &hi };
    let residual = interval_residual(&points, &obs)?;
    let pin = pinball(&d.view(), &obs)?;
    let mut rows = Vec::with_capacity(kept.len());
    for (n, (h, o, v)) in kept.into_iter().enumerate() {
        let mut row = Row::new(cx, h, &o);
        row.point = v;
        row.residual = residual[n];
        for (j, &tau) in DEFAULT_LEVELS.iter().enumerate() {
            row.levels
                .push((LevelMetric::Pinball, tau, pin[n * k + j], None));
        }
        rows.push(row);
    }
    Ok(rows)
}

/// The reference's head for the observation at `key`, issued at the target step's start.
pub(super) fn head(cx: &Ctx, kind: ReferenceKind, key: &ObsKey, issued_at: i64) -> Head {
    let (target, series, t) = key;
    let def = &cx.c.world.def;
    let id = prediction_id(&PredictionKey {
        world: &def.name,
        world_kind: cx.c.stamp.world_kind,
        target: &target.0,
        series_key: &series.0,
        producer: family(kind),
        model_version: VERSION,
        config_hash: CONFIG_HASH,
        issued_at_us: issued_at,
        target_step: *t,
    });
    Head {
        id,
        series: series.clone(),
        target: target.clone(),
        producer: ModelRef {
            model_id: uuid::Uuid::nil(),
            family: Arc::from(family(kind)),
            version: Arc::from(VERSION),
            config_hash: Arc::from(CONFIG_HASH),
        },
        horizon: 0,
        issued_at,
        pred_recorded_at: issued_at,
        backfill: false,
        t: *t,
        support_violation: 0,
    }
}

/// `ref:seasonal_naive`'s past: ȳ of the merged observation one season back, when it counts.
fn past_value(cx: &Ctx, kind: ReferenceKind, season: Option<u32>, key: &ObsKey) -> Option<f64> {
    if kind != ReferenceKind::SeasonalNaive {
        return None;
    }
    let back = key.2.checked_sub(i64::from(season?))?;
    let past = (key.0.clone(), key.1.clone(), back);
    cx.obs.get(&past).filter(|o| o.counts()).map(Obs::y_bar)
}

/// Whether reference `kind` gives a row at `key` now, by [`reference_dists`]'s rules: the
/// observation is scoreable, and the reference value (0, or the usable past) lies in the
/// support. The retraction rule's mirror of [`reference_rows`].
pub(super) fn yields(cx: &Ctx, target: &TargetDef, kind: ReferenceKind, key: &ObsKey) -> bool {
    let s = support(target);
    let in_support = |v: f64| v.is_finite() && s.lo <= v && v <= s.hi;
    let season =
        cx.c.world
            .def
            .stages
            .iter()
            .find(|st| st.name == target.stage)
            .and_then(|st| st.season);
    cx.scoreable(key).is_some()
        && match kind {
            ReferenceKind::Zero => in_support(0.0),
            ReferenceKind::SeasonalNaive => {
                past_value(cx, kind, season, key).is_some_and(in_support)
            }
        }
}
