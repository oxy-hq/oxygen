//! Retractions (design §10.2, Call 57): a previously scored id that no longer gives a score row is
//! superseded, so a reader never shows a score its inputs no longer support.
//!
//! An id is retracted when `prior.scored` holds it, its own key or a key it reads changed in
//! this run (`Ctx::touched`: L1 brought a new version), and it no longer gives a row: its own
//! observation turned `missing` or `closed`, an occurrence row's interval no longer decides the
//! outcome, a `given:` row's occurrence turned not occurred, or a seasonal reference's past
//! became unusable. Every producer's prediction and every reference is covered.
//!
//! A retraction reuses the excluded kind [`CensorKind::Closed`] (§8.3: stored, never scored,
//! excluded from every aggregate and denominator), so no wire code is added. Its metrics are
//! NULL: no distribution, `z`/`pit_u`/`log_score` `None`, not informative, no value weight, no
//! level rows; `residual`, `point` and `y_ref` hold 0 placeholders the store writes as NULL. It
//! carries the key's current observation version and `observed_at` (the new one when its own key
//! changed), so it is at least as new as the score it supersedes on `obs_observed_at` and wins
//! on the run's later `written_at_us` (stamped by the ledger, strictly increasing per world). A
//! restore is a changed key again, so `Ctx::stale` re-scores the row, which wins the same way.

use super::emit::{Head, Row};
use super::{Ctx, ObsKey, is_quantity, predictions, refs};
use crate::error::KResult;
use crate::grain::{grain_of, step_start_utc_us};
use oxy_airdynamic_wire::codes::CensorKind;
use oxy_airdynamic_wire::world::{ReferenceKind, TargetDef};

/// Every retraction this run owes.
pub(super) fn retractions(cx: &Ctx) -> KResult<Vec<Row>> {
    let mut rows = prediction_retractions(cx);
    for target in cx.c.world.def.targets.iter().filter(|t| is_quantity(t)) {
        for &kind in &cx.c.world.def.scoring.references {
            rows.extend(reference_retractions(cx, target, kind)?);
        }
    }
    Ok(rows)
}

fn prediction_retractions(cx: &Ctx) -> Vec<Row> {
    let mut rows = Vec::new();
    for &p in cx.preds.values() {
        let (b, i) = (p.b, p.i);
        let key = (b.target[i].clone(), b.series[i].clone(), b.t[i]);
        let owed = cx.in_window(key.2)
            && cx.c.prior.scored.contains_key(&b.id[i])
            && cx.touched(&key, None)
            && !predictions::yields(cx, p, &key);
        if owed {
            rows.extend(retraction(cx, predictions::head(p), &key));
        }
    }
    rows
}

fn reference_retractions(cx: &Ctx, target: &TargetDef, kind: ReferenceKind) -> KResult<Vec<Row>> {
    let Some(stage) =
        cx.c.world
            .def
            .stages
            .iter()
            .find(|s| s.name == target.stage)
    else {
        return Ok(Vec::new());
    };
    let grain = grain_of(&stage.grain)?;
    let season = stage
        .season
        .filter(|_| kind == ReferenceKind::SeasonalNaive);
    let mut rows = Vec::new();
    let keys = cx
        .obs
        .keys()
        .filter(|k| *k.0.0 == *target.name && cx.in_window(k.2));
    for key in keys.filter(|k| cx.touched(k, season)) {
        let head = refs::head(cx, kind, key, step_start_utc_us(&grain, key.2));
        if cx.c.prior.scored.contains_key(&head.id) && !refs::yields(cx, target, kind, key) {
            rows.extend(retraction(cx, head, key));
        }
    }
    Ok(rows)
}

/// The retraction row of `head` at `key` (module doc).
fn retraction(cx: &Ctx, head: Head, key: &ObsKey) -> Option<Row> {
    let obs = cx.obs.get(key)?;
    let mut row = Row::new(cx, head, obs);
    row.kind = CensorKind::Closed;
    row.informative = false;
    row.value_weight = None;
    row.y_ref = 0.0;
    Some(row)
}
