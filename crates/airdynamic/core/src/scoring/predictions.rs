//! The producers' rows: quantile rows over their distribution, point-only rows on their
//! residual, occurrence rows on `1[occurred] − prob`.

use super::emit::{Head, Row};
use super::{Ctx, Obs, ObsKey, PredRow};
use crate::dist::{Dists, Intervals, Support};
use crate::error::KResult;
use crate::rows::{Finding, FindingBatch};
use crate::score::{brier, coverage, interval_residual, log_score, pinball, pit};
use oxy_airdynamic_wire::codes::{CheckCode, LevelMetric};
use oxy_airdynamic_wire::hash::seed_for;
use oxy_airdynamic_wire::world::TargetDef;
use std::collections::BTreeMap;

/// A row picked for scoring, with its observation and target.
struct Pick<'a> {
    row: PredRow<'a>,
    obs: Obs,
    target: &'a TargetDef,
}

/// Quantile rows grouped by (target, level grid bits).
type Groups<'a> = BTreeMap<(&'a str, Vec<u64>), Vec<Pick<'a>>>;

/// Scores every prediction due (module doc of `scoring`); an undecided occurrence row is a
/// `Missing` finding in `findings`.
pub(super) fn score_predictions(cx: &Ctx, findings: &mut FindingBatch) -> KResult<Vec<Row>> {
    let mut rows = Vec::new();
    let mut groups: Groups = BTreeMap::new();
    for pick in due(cx) {
        let p = pick.row;
        if p.b.prob[p.i].is_some() {
            occurrence(cx, &pick, &mut rows, findings)?;
        } else if p.b.levels.is_empty() {
            rows.push(point_only(cx, &pick)?);
        } else {
            let bits = p.b.levels.iter().map(|l| l.to_bits()).collect();
            groups
                .entry((pick.target.name.as_str(), bits))
                .or_default()
                .push(pick);
        }
    }
    for picks in groups.values() {
        rows.extend(distribution_rows(cx, picks)?);
    }
    Ok(rows)
}

/// The merged predictions in the window whose observation is scoreable and not yet scored at
/// its version.
fn due<'a>(cx: &'a Ctx<'a>) -> Vec<Pick<'a>> {
    let mut out = Vec::new();
    for &row in cx.preds.values() {
        let (b, i) = (row.b, row.i);
        if !cx.in_window(b.t[i]) {
            continue;
        }
        let key = (b.target[i].clone(), b.series[i].clone(), b.t[i]);
        let (Some(obs), Some(target)) = (cx.scoreable(&key), cx.target(&b.target[i])) else {
            continue;
        };
        if !cx.stale(&head(row), &key, obs, None) {
            continue;
        }
        out.push(Pick {
            row,
            obs: *obs,
            target,
        });
    }
    out
}

pub(super) fn head(p: PredRow) -> Head {
    let (b, i) = (p.b, p.i);
    Head {
        id: b.id[i],
        series: b.series[i].clone(),
        target: b.target[i].clone(),
        producer: b.producer[i].clone(),
        horizon: b.horizon[i],
        issued_at: b.issued_at[i],
        pred_recorded_at: b.recorded_at[i],
        backfill: b.backfill[i],
        t: b.t[i],
        support_violation: b.support_violation[i],
    }
}

fn support(t: &TargetDef) -> Support {
    Support {
        lo: t.support[0],
        hi: t.support[1],
    }
}

/// `prob` scored where the interval decides the outcome; `brier` refuses a `prob` outside
/// `[0, 1]`.
fn occurrence(
    cx: &Ctx,
    pick: &Pick,
    rows: &mut Vec<Row>,
    findings: &mut FindingBatch,
) -> KResult<()> {
    let (p, o) = (pick.row, &pick.obs);
    let prob = p.b.prob[p.i].unwrap_or(f64::NAN);
    let occurred = if let Some(occurred) = decided(o) {
        occurred
    } else {
        brier(&[prob], &[false])?;
        findings.push(Finding {
            check: CheckCode::Missing,
            target: Some(p.b.target[p.i].clone()),
            producer: Some(p.b.producer[p.i].family.clone()),
            series: Some(p.b.series[p.i].clone()),
            t: Some(p.b.t[p.i]),
            count: 1,
            value: None,
        });
        return Ok(());
    };
    brier(&[prob], &[occurred])?;
    let hit = if occurred { 1.0 } else { 0.0 };
    let mut row = Row::new(cx, head(p), o);
    row.residual = hit - prob;
    row.point = prob;
    row.y_ref = hit;
    rows.push(row);
    Ok(())
}

/// Whether the interval decides an occurrence: `lo > 0` occurred, `hi ≤ 0` did not.
fn decided(o: &Obs) -> Option<bool> {
    if o.lo > 0.0 {
        Some(true)
    } else if o.hi <= 0.0 {
        Some(false)
    } else {
        None
    }
}

/// Whether the prediction `p` gives a score row at `key` now: its observation is scoreable and,
/// for an occurrence row, decides the outcome. The retraction rule's mirror of this module.
pub(super) fn yields(cx: &Ctx, p: PredRow, key: &ObsKey) -> bool {
    cx.scoreable(key)
        .is_some_and(|o| p.b.prob[p.i].is_none() || decided(o).is_some())
}

/// A row with a point and no quantiles: its residual only.
fn point_only(cx: &Ctx, pick: &Pick) -> KResult<Row> {
    let (p, o) = (pick.row, &pick.obs);
    let point = p.b.point[p.i].unwrap_or(f64::NAN);
    let residual = interval_residual(
        &[point],
        &Intervals {
            lo: &[o.lo],
            hi: &[o.hi],
        },
    )?;
    let mut row = Row::new(cx, head(p), o);
    row.point = point;
    row.residual = residual[0];
    Ok(row)
}

/// A group's columns: quantiles, observation bounds and seeds, row by row.
#[derive(Default)]
struct Columns {
    values: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
    seeds: Vec<u64>,
}

impl Columns {
    fn of(picks: &[Pick], k: usize) -> Self {
        let mut c = Columns::default();
        for pk in picks {
            let (b, i) = (pk.row.b, pk.row.i);
            c.values.extend_from_slice(&b.q[i * k..(i + 1) * k]);
            c.lo.push(pk.obs.lo);
            c.hi.push(pk.obs.hi);
            c.seeds.push(seed_for(&b.id[i], &pk.obs.version));
        }
        c
    }
}

/// One `Dists` over a group of rows sharing a target and a level grid.
fn distribution_rows(cx: &Ctx, picks: &[Pick]) -> KResult<Vec<Row>> {
    let Some(first) = picks.first() else {
        return Ok(Vec::new());
    };
    let levels = &first.row.b.levels;
    let cols = Columns::of(picks, levels.len());
    let d = Dists {
        levels,
        values: &cols.values,
        support: support(first.target),
    };
    let obs = Intervals {
        lo: &cols.lo,
        hi: &cols.hi,
    };
    let central = &cx.c.world.def.scoring.coverage;
    let points: Vec<f64> = picks
        .iter()
        .enumerate()
        .map(|(n, pk)| pk.row.b.point[pk.row.i].unwrap_or_else(|| d.row(n).quantile(0.5)))
        .collect();
    let m = Metrics {
        pit: pit(&d, &obs, &cols.seeds)?,
        cover: coverage(&d, &obs, central)?,
        pinball: pinball(&d, &obs)?,
        log: log_score(&d, &obs)?,
        residual: interval_residual(&points, &obs)?,
    };
    let mut rows = Vec::with_capacity(picks.len());
    for (n, pk) in picks.iter().enumerate() {
        let mut row = Row::new(cx, head(pk.row), &pk.obs);
        row.point = points[n];
        m.fill(&mut row, n, (levels, central));
        rows.push(row);
    }
    Ok(rows)
}

/// The kernels' outputs over one group.
struct Metrics {
    pit: crate::score::PitOut,
    cover: crate::score::CoverageOut,
    pinball: Vec<f64>,
    log: crate::score::LogScoreOut,
    residual: Vec<f64>,
}

impl Metrics {
    /// Row `n`'s distribution columns, cover cells and level rows.
    fn fill(&self, row: &mut Row, n: usize, (levels, central): (&[f64], &[f64])) {
        let (k, l) = (levels.len(), central.len());
        row.residual = self.residual[n];
        row.has_dist = true;
        row.pit_u = Some(self.pit.u[n]);
        row.z = Some(self.pit.z[n]);
        row.informative = self.pit.informative[n];
        row.log_score = Some(self.log.value[n]);
        row.zero_mass = self.log.zero_mass[n];
        row.credit = self.cover.credit[n * l..(n + 1) * l].to_vec();
        row.state = self.cover.state[n * l..(n + 1) * l].to_vec();
        for (j, &tau) in levels.iter().enumerate() {
            let v = self.pinball[n * k + j];
            row.levels.push((LevelMetric::Pinball, tau, v, None));
        }
        for (j, &c) in central.iter().enumerate() {
            let state = Some(row.state[j]);
            row.levels
                .push((LevelMetric::Coverage, c, row.credit[j], state));
        }
    }
}
