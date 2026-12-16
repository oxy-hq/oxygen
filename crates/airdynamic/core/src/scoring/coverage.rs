//! Entity coverage and concentration (§8.6), per (target, producer), before scoring.
//!
//! A target's entities are its series with a scoreable observation in the window; an entity's
//! units are `max(ȳ, 0)` summed over those rows (a target whose support admits negatives counts
//! only its positive mass). A producer is present on an entity when it has at least one
//! prediction of it in the window. Every producer that declares the target is measured, one
//! with no rows included.
//!
//! - `LowCoverage` when the entity share or the unit share is below `coverage_floor`, with
//!   `value` = the entity share.
//! - `Concentration` whenever the producer's present entities hold units, with `value` = the top
//!   entity's share of them and `series` = that entity's; an entity is new when its first
//!   committed observation is at or after `from` (or it has none).

use super::Ctx;
use crate::batch::{SeriesKey, TargetId};
use crate::error::KResult;
use crate::reference::{concentration, entity_coverage};
use crate::rows::{Finding, FindingBatch};
use oxy_airdynamic_wire::codes::CheckCode;
use oxy_airdynamic_wire::world::{ProducerDef, TargetDef};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

fn produces(p: &ProducerDef, target: &str) -> bool {
    p.targets.iter().flatten().any(|t| t == target) || p.target.as_deref() == Some(target)
}

/// Every target's coverage and concentration findings, targets and producers in declaration
/// order.
pub(super) fn findings(cx: &Ctx) -> KResult<FindingBatch> {
    let mut out = FindingBatch::default();
    let def = &cx.c.world.def;
    for target in &def.targets {
        let units = units_of(cx, target);
        for p in def.producers.iter().filter(|p| produces(p, &target.name)) {
            let present = present(cx, target, &p.name);
            producer_findings(cx, (target, p), &units, &present, &mut out)?;
        }
    }
    Ok(out)
}

/// Per entity (series), its units over its scoreable observations in the window.
fn units_of(cx: &Ctx, target: &TargetDef) -> BTreeMap<SeriesKey, f64> {
    let mut units = BTreeMap::new();
    for (key, o) in cx.scoreable_of(target) {
        *units.entry(key.1).or_insert(0.0) += o.y_bar().max(0.0);
    }
    units
}

/// The series `producer` predicts for `target` in the window.
fn present(cx: &Ctx, target: &TargetDef, producer: &str) -> BTreeSet<SeriesKey> {
    cx.preds
        .values()
        .filter(|r| {
            let (b, i) = (r.b, r.i);
            *b.target[i].0 == *target.name
                && &*b.producer[i].family == producer
                && cx.in_window(b.t[i])
        })
        .map(|r| r.b.series[r.i].clone())
        .collect()
}

fn producer_findings(
    cx: &Ctx,
    (target, p): (&TargetDef, &ProducerDef),
    units: &BTreeMap<SeriesKey, f64>,
    present: &BTreeSet<SeriesKey>,
    out: &mut FindingBatch,
) -> KResult<()> {
    let flags: Vec<bool> = units.keys().map(|s| present.contains(s)).collect();
    let values: Vec<f64> = units.values().copied().collect();
    let shares = entity_coverage(&values, &flags)?;
    let floor = cx.c.world.def.scoring.coverage_floor;
    let finding = |check, series, value| Finding {
        check,
        target: Some(TargetId::from(target.name.as_str())),
        producer: Some(Arc::from(p.name.as_str())),
        series,
        t: None,
        count: 1,
        value: Some(value),
    };
    if shares.entity_share < floor || shares.unit_share < floor {
        out.push(finding(CheckCode::LowCoverage, None, shares.entity_share));
    }
    let mine: Vec<(&SeriesKey, f64)> = units
        .iter()
        .filter(|(s, _)| present.contains(*s))
        .map(|(s, &u)| (s, u))
        .collect();
    let mine_units: Vec<f64> = mine.iter().map(|(_, u)| *u).collect();
    let is_new: Vec<bool> = mine.iter().map(|(s, _)| is_new(cx, target, s)).collect();
    let c = concentration(&mine_units, &is_new)?;
    if let Some(top) = c.top_idx {
        let series = mine[top as usize].0.clone();
        out.push(finding(CheckCode::Concentration, Some(series), c.top_share));
    }
    Ok(())
}

fn is_new(cx: &Ctx, target: &TargetDef, series: &SeriesKey) -> bool {
    let key = (TargetId::from(target.name.as_str()), series.clone());
    cx.c.prior
        .entity_first_t
        .get(&key)
        .is_none_or(|&first| first >= cx.c.window.from)
}
