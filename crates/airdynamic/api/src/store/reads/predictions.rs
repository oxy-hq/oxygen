//! The newest committed version of each prediction a filter keeps, with its quantiles, one
//! batch per level grid (design §10.2: newest by `recorded_at`, then `written_at`, then
//! `run_id`).
//!
//! A version's quantiles are read from its own run only (join on `run_id`), so an older
//! version's grid never leaks into the newest one. Levels come back in ascending order, which
//! is the order they were written in: `append` refuses a grid that is not strictly increasing.

use super::cells::Row;
use super::sql::{Keyed, Scope, txt, us};
use oxy_airdynamic::batch::{ModelRef, PredictionBatch, SeriesKey, TargetId};
use oxy_airdynamic::ports::PortError;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The columns read, in order; `level` and `value` are the quantile's (`NULL` with no grid).
const COLS: &[&str] = &[
    "p.prediction_id",
    "p.series_key",
    "p.target",
    "p.t",
    "p.issued_at",
    "p.recorded_at",
    "p.horizon",
    "p.model_id",
    "p.producer",
    "p.model_version",
    "p.config_hash",
    "p.point",
    "p.epistemic_sd",
    "p.prob",
    "p.backfill",
    "p.support_violation",
    "q.level",
    "q.value",
];

/// The statement: the newest version of each prediction `filter` keeps (filtering versions
/// before picking the newest), joined to that version's quantiles.
pub(super) fn select(scope: &Scope<'_>, filter: &str) -> String {
    let newest = Keyed {
        table: "predictions",
        key: "prediction_id",
        filter: format!("{} AND ({filter})", scope.visible()),
    }
    .ranked("recorded_at DESC, written_at DESC, run_id DESC");
    // Only the grids of the winning predictions: the join below keeps nothing else, so
    // deduping the world's whole table first would be wasted work on every read.
    let quantiles = Keyed {
        table: "prediction_quantiles",
        key: "prediction_id, level",
        filter: format!(
            "{} AND (prediction_id, run_id) IN (SELECT prediction_id, run_id FROM {newest})",
            Scope {
                world: scope.world,
                kind: None,
            }
            .visible()
        ),
    }
    .deduped();
    let cols: Vec<String> = COLS
        .iter()
        .map(|c| match *c {
            "p.issued_at" | "p.recorded_at" => us(c),
            _ => txt(c),
        })
        .collect();
    format!(
        "SELECT {} FROM {newest} AS p LEFT JOIN {quantiles} AS q \
         ON q.prediction_id = p.prediction_id AND q.run_id = p.run_id \
         ORDER BY p.prediction_id, q.level",
        cols.join(", ")
    )
}

/// One prediction as read: its own columns, then its grid.
struct Read {
    id: [u8; 16],
    head: PredictionBatch,
    levels: Vec<f64>,
    q: Vec<f64>,
}

fn producer(r: &Row<'_>) -> Result<ModelRef, PortError> {
    Ok(ModelRef {
        model_id: r.uuid(7)?,
        family: Arc::from(r.text(8)?),
        version: Arc::from(r.text(9)?),
        config_hash: Arc::from(r.text(10)?),
    })
}

/// A one-row batch of `r`'s prediction columns, with no grid.
fn head(r: &Row<'_>) -> Result<PredictionBatch, PortError> {
    Ok(PredictionBatch {
        id: vec![r.id(0)?],
        series: vec![SeriesKey(Arc::from(r.text(1)?))],
        target: vec![TargetId(Arc::from(r.text(2)?))],
        t: vec![r.num(3)?],
        issued_at: vec![r.num(4)?],
        recorded_at: vec![r.num(5)?],
        horizon: vec![r.narrow(6)?],
        producer: vec![producer(r)?],
        levels: vec![],
        q: vec![],
        point: vec![r.opt_num(11)?],
        epistemic_sd: vec![r.opt_num(12)?],
        prob: vec![r.opt_num(13)?],
        backfill: vec![r.bool(14)?],
        support_violation: vec![r.narrow(15)?],
    })
}

/// Rows of one prediction are adjacent (ordered by id, then level): fold them into one
/// [`Read`] each.
fn fold(rows: &[Vec<Option<String>>]) -> Result<Vec<Read>, PortError> {
    let mut out: Vec<Read> = Vec::new();
    for cells in rows {
        let r = Row::new("predictions", cells);
        let id = r.id(0)?;
        if out.last().is_none_or(|p| p.id != id) {
            out.push(Read {
                id,
                head: head(&r)?,
                levels: vec![],
                q: vec![],
            });
        }
        let last = out.last_mut().expect("pushed above");
        if let Some(level) = r.opt_num::<f64>(16)? {
            last.levels.push(level);
            last.q.push(r.num(17)?);
        }
    }
    Ok(out)
}

fn push(dst: &mut PredictionBatch, src: PredictionBatch, q: Vec<f64>) {
    dst.id.extend(src.id);
    dst.series.extend(src.series);
    dst.target.extend(src.target);
    dst.t.extend(src.t);
    dst.issued_at.extend(src.issued_at);
    dst.recorded_at.extend(src.recorded_at);
    dst.horizon.extend(src.horizon);
    dst.producer.extend(src.producer);
    dst.q.extend(q);
    dst.point.extend(src.point);
    dst.epistemic_sd.extend(src.epistemic_sd);
    dst.prob.extend(src.prob);
    dst.backfill.extend(src.backfill);
    dst.support_violation.extend(src.support_violation);
}

/// The rows of [`select`] as one batch per level grid, grids and rows in ascending order.
pub(super) fn parse(rows: &[Vec<Option<String>>]) -> Result<Vec<PredictionBatch>, PortError> {
    let mut grids: BTreeMap<Vec<u64>, PredictionBatch> = BTreeMap::new();
    for p in fold(rows)? {
        let bits = p.levels.iter().map(|l| l.to_bits()).collect();
        let dst = grids.entry(bits).or_insert_with(|| PredictionBatch {
            levels: p.levels.clone(),
            ..PredictionBatch::default()
        });
        push(dst, p.head, p.q);
    }
    Ok(grids.into_values().collect())
}
