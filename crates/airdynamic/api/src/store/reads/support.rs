//! `support_bins` read back into [`SupportBins`]: for each (producer, model version), the put
//! whose `model` row is newest by `fitted_at`, then `written_at`, then `run_id`, and every row
//! of that put (the row kinds are in `write/support.rs`). A bin row's `bin` is its position, so
//! rows come back by kind, then position, then code.

use super::cells::Row;
use super::sql::{Keyed, Scope, txt};
use oxy_airdynamic::batch::FeatureId;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::SupportBins;
use oxy_airdynamic::support::{PairSummary, SupportParams, SupportSummary};
use std::sync::Arc;

const COLS: &[&str] = &[
    "producer",
    "model_version",
    "row_kind",
    "code",
    "bin",
    "feature",
    "condition",
    "bin_lo",
    "bin_hi",
    "count",
    "range_lo",
    "range_hi",
    "seen_lo",
    "seen_hi",
    "bins",
    "tail",
    "n_min",
];

/// Every row of the newest put per (producer, model version) of the producers `filter` keeps.
/// Support is per world, read across world kinds.
pub(super) fn select(world: &str, filter: &str) -> String {
    let scope = Scope { world, kind: None };
    let models = Keyed {
        table: "support_bins",
        key: "producer, model_version",
        filter: format!("{} AND row_kind = 'model' AND ({filter})", scope.visible()),
    }
    .ranked("fitted_at DESC, written_at DESC, run_id DESC");
    let rows = Keyed {
        table: "support_bins",
        key: "producer, model_version, row_kind, code, bin",
        filter: format!("{} AND ({filter})", scope.visible()),
    }
    .deduped();
    let cols: Vec<String> = COLS.iter().map(|c| txt(&format!("s.{c}"))).collect();
    format!(
        "SELECT {} FROM {rows} AS s JOIN {models} AS m ON s.run_id = m.run_id \
         AND s.producer = m.producer AND s.model_version = m.model_version \
         ORDER BY s.producer, s.model_version, s.row_kind, s.bin, s.code",
        cols.join(", ")
    )
}

fn empty(producer: &str, version: &str) -> SupportBins {
    SupportBins {
        producer: Arc::from(producer),
        model_version: Arc::from(version),
        features: vec![],
        params: SupportParams {
            bins: 0,
            tail: 0.0,
            n_min: 0,
        },
        summary: SupportSummary {
            feature: vec![],
            bin_lo: vec![],
            bin_hi: vec![],
            count: vec![],
            range_lo: vec![],
            range_hi: vec![],
        },
        pairs: vec![],
        pair_summary: None,
    }
}

fn fault(why: &str) -> PortError {
    PortError::Refused(format!("airdynamic support_bins: {why}"))
}

/// A row's `code` as the index into features (or, past them, pairs).
fn code(r: &Row<'_>) -> Result<usize, PortError> {
    r.narrow(3)
}

fn pair_summary(b: &mut SupportBins) -> &mut PairSummary {
    b.pair_summary.get_or_insert_with(|| PairSummary {
        pair: vec![],
        bin_lo: vec![],
        bin_hi: vec![],
        seen_lo: vec![],
        seen_hi: vec![],
    })
}

fn fold_model(b: &mut SupportBins, r: &Row<'_>) -> Result<(), PortError> {
    b.params = SupportParams {
        bins: r.narrow(14)?,
        tail: r.num(15)?,
        n_min: r.narrow(16)?,
    };
    Ok(())
}

fn fold_feature(b: &mut SupportBins, r: &Row<'_>) -> Result<(), PortError> {
    b.features.push(FeatureId(Arc::from(r.text(5)?)));
    b.summary.range_lo.push(r.num(10)?);
    b.summary.range_hi.push(r.num(11)?);
    Ok(())
}

fn fold_bin(b: &mut SupportBins, r: &Row<'_>) -> Result<(), PortError> {
    b.summary.feature.push(r.narrow(3)?);
    b.summary.bin_lo.push(r.num(7)?);
    b.summary.bin_hi.push(r.num(8)?);
    b.summary.count.push(r.narrow(9)?);
    Ok(())
}

fn fold_pair(b: &mut SupportBins, r: &Row<'_>) -> Result<(), PortError> {
    let (action, condition) = (r.text(5)?, r.text(6)?);
    b.pairs.push((
        FeatureId(Arc::from(action)),
        FeatureId(Arc::from(condition)),
    ));
    Ok(())
}

fn fold_pair_bin(b: &mut SupportBins, r: &Row<'_>) -> Result<(), PortError> {
    let base = b.features.len() + 1;
    let pair = code(r)?
        .checked_sub(base)
        .and_then(|p| u16::try_from(p).ok())
        .ok_or_else(|| fault("a pair bin's code names no pair"))?;
    let s = pair_summary(b);
    s.pair.push(pair);
    s.bin_lo.push(r.num(7)?);
    s.bin_hi.push(r.num(8)?);
    s.seen_lo.push(r.num(12)?);
    s.seen_hi.push(r.num(13)?);
    Ok(())
}

/// Folds one row into `b`. Rows of a kind come by position, then code, so features and pairs
/// arrive in index order, and every bin in its position.
fn fold(b: &mut SupportBins, r: &Row<'_>) -> Result<(), PortError> {
    match r.text(2)? {
        "model" => fold_model(b, r),
        "feature" => fold_feature(b, r),
        "bin" => fold_bin(b, r),
        "pair" => fold_pair(b, r),
        "pair_summary" => {
            pair_summary(b);
            Ok(())
        }
        "pair_bin" => fold_pair_bin(b, r),
        other => Err(fault(&format!("unknown row_kind {other:?}"))),
    }
}

/// The rows of [`select`], one [`SupportBins`] per (producer, model version), in that order.
///
/// The row kinds sort `bin` < `feature` < `model` < `pair` < `pair_bin` < `pair_summary`, so
/// a put's rows are buffered and folded in dependency order: features before pairs (a pair's
/// code counts the features), and the pair summary marker before its bins.
pub(super) fn parse(rows: &[Vec<Option<String>>]) -> Result<Vec<SupportBins>, PortError> {
    let mut out: Vec<(SupportBins, Vec<Row<'_>>)> = Vec::new();
    for cells in rows {
        let r = Row::new("support_bins", cells);
        let (producer, version) = (r.text(0)?, r.text(1)?);
        let same = out
            .last()
            .is_some_and(|(b, _)| &*b.producer == producer && &*b.model_version == version);
        if !same {
            out.push((empty(producer, version), vec![]));
        }
        out.last_mut().expect("pushed above").1.push(r);
    }
    const ORDER: [&str; 6] = [
        "model",
        "feature",
        "bin",
        "pair",
        "pair_summary",
        "pair_bin",
    ];
    out.into_iter()
        .map(|(mut b, rows)| {
            for kind in ORDER {
                for r in rows
                    .iter()
                    .filter(|r| r.cells.get(2).and_then(|c| c.as_deref()) == Some(kind))
                {
                    fold(&mut b, r)?;
                }
            }
            Ok(b)
        })
        .collect()
}
