//! `support_bins` rows: one producer model's training support, as the support task writes it.
//!
//! Each put is one run, and its rows say everything [`SupportBins`] holds, so a read restores
//! it exactly, an empty fit and "pairs but no pair summary" included. `row_kind` tells the rows
//! apart (every row carries `producer`, `model_version` and `fitted_at`):
//! - `model`, exactly one: the parameters (`bins`, `tail`, `n_min`);
//! - `feature`, one per feature: `code` its index, `feature` its name, and its tail range in
//!   `range_lo`/`range_hi`;
//! - `bin`, one per marginal bin: `code` the feature's index, `bin` the bin's position in the
//!   summary, and `bin_lo`, `bin_hi`, `count`;
//! - `pair`, one per (action, condition): `code` = feature count + 1 + the pair's index,
//!   `feature` the action and `condition` the condition;
//! - `pair_summary`, one when the pair summary is present (it may hold no bins);
//! - `pair_bin`, one per pair bin: `code` as its pair's, `bin` its position, and `bin_lo`,
//!   `bin_hi`, `seen_lo`, `seen_hi`.
//!
//! A put is refused, with nothing written, when its columns disagree in length, a bin names a
//! feature or pair that is not declared, a float is not finite, or a count passes `i64::MAX`.

use super::{Run, Table, inserts};
use crate::store::sql::{f64_lit, str_lit};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::SupportBins;

pub(in crate::store) const SUPPORT_BINS: Table = Table {
    name: "support_bins",
    cols: "producer, model_version, row_kind, code, bin, feature, condition, bin_lo, bin_hi, \
           count, range_lo, range_hi, seen_lo, seen_hi, bins, tail, n_min, fitted_at",
};

fn refused(why: &str) -> PortError {
    PortError::Refused(format!("support bins: {why}"))
}

/// One row's cells after `producer, model_version, row_kind`, `NULL` unless set.
#[derive(Default)]
struct Cells {
    code: Option<usize>,
    bin: Option<usize>,
    feature: Option<String>,
    condition: Option<String>,
    floats: [Option<f64>; 6],
    count: Option<i64>,
}

/// `floats` are `bin_lo, bin_hi, range_lo, range_hi, seen_lo, seen_hi`, in column order.
const BIN_LO: usize = 0;
const BIN_HI: usize = 1;
const RANGE_LO: usize = 2;
const RANGE_HI: usize = 3;
const SEEN_LO: usize = 4;
const SEEN_HI: usize = 5;

fn opt<T: ToString>(v: Option<T>) -> String {
    v.map_or_else(|| "NULL".to_string(), |v| v.to_string())
}

fn finite(v: f64) -> Result<f64, PortError> {
    match v.is_finite() {
        true => Ok(v),
        false => Err(refused("a bin edge, range or seen bound is not finite")),
    }
}

fn count(v: u64) -> Result<i64, PortError> {
    i64::try_from(v).map_err(|_| refused("a count passes i64::MAX"))
}

/// Every column has `n` entries.
fn same_len(n: usize, lens: &[usize]) -> Result<(), PortError> {
    match lens.iter().all(|&l| l == n) {
        true => Ok(()),
        false => Err(refused("its columns differ in length")),
    }
}

struct Writer<'a> {
    run: &'a Run<'a>,
    head: [String; 2],
    rows: Vec<String>,
}

impl Writer<'_> {
    fn push(&mut self, kind: &str, c: Cells, params: [String; 3]) {
        let [lo, hi, rlo, rhi, slo, shi] = c.floats.map(|f| f.map_or("NULL".into(), f64_lit));
        let [bins, tail, n_min] = params;
        let cells = [
            self.head[0].clone(),
            self.head[1].clone(),
            str_lit(kind),
            opt(c.code),
            opt(c.bin),
            c.feature.as_deref().map_or("NULL".into(), str_lit),
            c.condition.as_deref().map_or("NULL".into(), str_lit),
            lo,
            hi,
            opt(c.count),
            rlo,
            rhi,
            slo,
            shi,
            bins,
            tail,
            n_min,
            self.run.at(),
        ];
        self.rows.push(self.run.tuple(&cells));
    }

    fn row(&mut self, kind: &str, c: Cells) {
        self.push(kind, c, ["NULL".into(), "NULL".into(), "NULL".into()]);
    }
}

fn model(w: &mut Writer<'_>, b: &SupportBins) -> Result<(), PortError> {
    let p = &b.params;
    let params = [
        p.bins.to_string(),
        f64_lit(finite(p.tail)?),
        count(p.n_min)?.to_string(),
    ];
    w.push("model", Cells::default(), params);
    Ok(())
}

/// The six float columns with `set` filled in, each finite.
fn floats(set: &[(usize, f64)]) -> Result<[Option<f64>; 6], PortError> {
    let mut out = [None; 6];
    for &(i, v) in set {
        out[i] = Some(finite(v)?);
    }
    Ok(out)
}

/// One `feature` row per declared feature, with its tail range.
fn features(w: &mut Writer<'_>, b: &SupportBins) -> Result<(), PortError> {
    let s = &b.summary;
    same_len(b.features.len(), &[s.range_lo.len(), s.range_hi.len()])?;
    for (j, name) in b.features.iter().enumerate() {
        let c = Cells {
            code: Some(j),
            feature: Some(name.0.to_string()),
            floats: floats(&[(RANGE_LO, s.range_lo[j]), (RANGE_HI, s.range_hi[j])])?,
            ..Cells::default()
        };
        w.row("feature", c);
    }
    Ok(())
}

/// One `bin` row per marginal bin, at its position.
fn marginal_bins(w: &mut Writer<'_>, b: &SupportBins) -> Result<(), PortError> {
    let s = &b.summary;
    same_len(
        s.feature.len(),
        &[s.bin_lo.len(), s.bin_hi.len(), s.count.len()],
    )?;
    for (i, &f) in s.feature.iter().enumerate() {
        if usize::from(f) >= b.features.len() {
            return Err(refused("a bin names a feature that is not declared"));
        }
        let c = Cells {
            code: Some(usize::from(f)),
            bin: Some(i),
            floats: floats(&[(BIN_LO, s.bin_lo[i]), (BIN_HI, s.bin_hi[i])])?,
            count: Some(count(s.count[i])?),
            ..Cells::default()
        };
        w.row("bin", c);
    }
    Ok(())
}

/// One `pair` row per (action, condition).
fn pairs(w: &mut Writer<'_>, b: &SupportBins) {
    let base = b.features.len() + 1;
    for (j, (action, condition)) in b.pairs.iter().enumerate() {
        let c = Cells {
            code: Some(base + j),
            feature: Some(action.0.to_string()),
            condition: Some(condition.0.to_string()),
            ..Cells::default()
        };
        w.row("pair", c);
    }
}

/// The `pair_summary` marker when the summary is present, and one `pair_bin` row per bin.
fn pair_bins(w: &mut Writer<'_>, b: &SupportBins) -> Result<(), PortError> {
    let Some(s) = &b.pair_summary else {
        return Ok(());
    };
    w.row("pair_summary", Cells::default());
    let lens = [
        s.bin_lo.len(),
        s.bin_hi.len(),
        s.seen_lo.len(),
        s.seen_hi.len(),
    ];
    same_len(s.pair.len(), &lens)?;
    let base = b.features.len() + 1;
    for (i, &p) in s.pair.iter().enumerate() {
        if usize::from(p) >= b.pairs.len() {
            return Err(refused("a pair bin names a pair that is not declared"));
        }
        let set = [
            (BIN_LO, s.bin_lo[i]),
            (BIN_HI, s.bin_hi[i]),
            (SEEN_LO, s.seen_lo[i]),
            (SEEN_HI, s.seen_hi[i]),
        ];
        let c = Cells {
            code: Some(base + usize::from(p)),
            bin: Some(i),
            floats: floats(&set)?,
            ..Cells::default()
        };
        w.row("pair_bin", c);
    }
    Ok(())
}

/// The `INSERT`s that write `b` under `run`; refused, with nothing built, when it is out of
/// shape (see the module doc).
pub(in crate::store) fn statements(
    run: &Run<'_>,
    b: &SupportBins,
) -> Result<Vec<String>, PortError> {
    let mut w = Writer {
        run,
        head: [str_lit(&b.producer), str_lit(&b.model_version)],
        rows: vec![],
    };
    model(&mut w, b)?;
    features(&mut w, b)?;
    marginal_bins(&mut w, b)?;
    pairs(&mut w, b);
    pair_bins(&mut w, b)?;
    Ok(inserts(&SUPPORT_BINS, &w.rows))
}
