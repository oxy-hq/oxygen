//! The replay gate's report and checks (plan 5, Call 65; D5): what `airdynamic_builds.gate`
//! holds for a build. Promote reads `passed`; a pass stamps staging's `served_at` from `at`
//! while staging still points at the build.
//!
//! The checks are pure. The gate task (`oxy_api_airdynamic::gate_task`) replays a build over
//! the stage's recent history, `[settled_through − GATE_STEPS, to]`, so the unsettled tail is
//! in the window, and asks:
//!
//! - [`check_observed`]: is `observe`'s answer what a score run can take, one well-formed row
//!   per (entity, target, t) of its input, settled as [`crate::observation::BuiltinModule`]
//!   settles an exact one?
//! - [`check_same`]: did two `observe` calls with the same seed answer the same bits?
//!
//! Each failure names the export, and where there is one the row by position, target and step;
//! never an entity key or a measured value, since the report is stored in Oxy's Postgres. A
//! row of `observe`'s answer is named by its position in the answer, a row it lacks by its
//! position in the input.

use crate::ports::module::ObservedRows;
use crate::ports::semantic::{Column, StageRows};
use oxy_airdynamic_wire::codes::CensorKind;
use oxy_airdynamic_wire::world::WorldDef;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How many grain steps before `settled_through` the gate replays.
pub const GATE_STEPS: i64 = 56;

/// The most failures a report keeps; the rest are dropped.
pub const MAX_FAILURES: usize = 20;

/// One build's gate verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateReport {
    pub passed: bool,
    /// When the gate ran: UTC microseconds since the Unix epoch, the unit of the engine's
    /// `Clock`.
    pub at: i64,
    /// The window replayed, in grain steps: `[from, to]`.
    pub steps: [i64; 2],
    /// Stage rows the replay read.
    pub rows: usize,
    pub failures: Vec<GateFailure>,
}

impl GateReport {
    /// The verdict of `failures`: passed when there are none. At most [`MAX_FAILURES`] are
    /// kept.
    pub fn of(at: i64, steps: [i64; 2], rows: usize, mut failures: Vec<GateFailure>) -> Self {
        failures.truncate(MAX_FAILURES);
        Self {
            passed: failures.is_empty(),
            at,
            steps,
            rows,
            failures,
        }
    }
}

/// One reason a gate failed: the export and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateFailure {
    pub export: String,
    pub why: String,
}

impl GateFailure {
    pub fn new(export: &str, why: impl Into<String>) -> Self {
        Self {
            export: export.to_string(),
            why: why.into(),
        }
    }
}

fn observe_failure(why: String) -> GateFailure {
    GateFailure::new("observe", why)
}

/// How an observed row must be settled, from its input's actual (the built-in order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// A null actual: `missing`.
    Missing,
    /// A value past `settled_through`: `unsettled`.
    Unsettled,
    /// A value at or before it: anything but `unsettled`.
    Settled,
}

/// A numeric actual: `F64` (not NaN) or `I64`; text is no value, as the built-in reads it.
fn actual(c: Option<&Column>, i: usize) -> Option<f64> {
    match c? {
        Column::F64(v) => v.get(i).copied().flatten().filter(|x| !x.is_nan()),
        Column::I64(v) => v.get(i).copied().flatten().map(|x| x as f64),
        Column::Str(_) => None,
    }
}

fn expect(y: Option<f64>, t: i64, settled_through: i64) -> Expect {
    match y {
        None => Expect::Missing,
        Some(_) if t > settled_through => Expect::Unsettled,
        Some(_) => Expect::Settled,
    }
}

/// A censor kind as the world file and the SDK spell it.
fn kind_name(k: CensorKind) -> &'static str {
    match k {
        CensorKind::Exact => "exact",
        CensorKind::Right => "right",
        CensorKind::Left => "left",
        CensorKind::Interval => "interval",
        CensorKind::Missing => "missing",
        CensorKind::Closed => "closed",
        CensorKind::Unsettled => "unsettled",
    }
}

type Key<'a> = (&'a str, &'a str, i64);

/// `(target X, step T)`: the entity is left out, as the report is stored (module doc).
fn named((_, target, t): Key<'_>) -> String {
    format!("(target {target}, step {t})")
}

/// Every (entity, target, t) the answer must hold: the input row it comes from, and how it
/// must be settled.
fn expected<'a>(
    rows: &'a StageRows,
    def: &'a WorldDef,
    settled_through: i64,
) -> BTreeMap<Key<'a>, (usize, Expect)> {
    let mut out = BTreeMap::new();
    for target in &def.targets {
        let col = rows.columns.get(&target.actual);
        for (i, (entity, &t)) in rows.entity.iter().zip(&rows.t).enumerate() {
            let e = expect(actual(col, i), t, settled_through);
            out.insert((&**entity, target.name.as_str(), t), (i, e));
        }
    }
    out
}

/// Why one observed row is wrong, given how it must be settled; `None` when it is right.
fn row_issue(lo: f64, hi: f64, kind: CensorKind, want: Expect) -> Option<String> {
    if lo.is_nan() || hi.is_nan() {
        return Some("has a NaN bound".into());
    }
    if lo > hi {
        return Some("has lo above hi".into());
    }
    let k = kind_name(kind);
    match want {
        Expect::Missing if kind != CensorKind::Missing => Some(format!(
            "has a null actual, so must be `missing`, not `{k}`"
        )),
        Expect::Unsettled if kind != CensorKind::Unsettled => Some(format!(
            "is past settled_through, so must be `unsettled`, not `{k}`"
        )),
        Expect::Settled if kind == CensorKind::Unsettled => {
            Some("is at or before settled_through, so cannot be `unsettled`".into())
        }
        _ => None,
    }
}

fn same_lengths(out: &ObservedRows) -> bool {
    let n = out.t.len();
    [
        out.entity.len(),
        out.target.len(),
        out.lo.len(),
        out.hi.len(),
        out.kind.len(),
    ]
    .iter()
    .all(|&len| len == n)
}

/// `observe`'s answer `out` against its input `rows` (after `derive`): exactly one row per
/// (entity, target, t) of the input for every target of `def` (the gate passes a `def` holding
/// the observed stage's targets only), kinds 0–6 (the type holds it), `lo ≤ hi`, no NaN. A
/// null actual is `missing`; a non-null actual past `settled_through` is `unsettled`, and one at
/// or before it is not ([`crate::observation::BuiltinModule`]'s order). At most
/// [`MAX_FAILURES`] are returned.
pub fn check_observed(
    rows: &StageRows,
    out: &ObservedRows,
    def: &WorldDef,
    settled_through: i64,
) -> Vec<GateFailure> {
    if !same_lengths(out) {
        return vec![observe_failure(
            "answered columns of different lengths".into(),
        )];
    }
    let mut want = expected(rows, def, settled_through);
    let mut seen = BTreeMap::new();
    let mut failures = Vec::new();
    for i in 0..out.t.len() {
        let key = (&*out.entity[i], &*out.target[i].0, out.t[i]);
        let why = match (want.get(&key), seen.insert(key, ())) {
            (_, Some(())) => Some("is answered twice".to_string()),
            (None, None) => Some("is not a row of its input".to_string()),
            (Some(&(_, w)), None) => row_issue(out.lo[i], out.hi[i], out.kind[i], w),
        };
        if let Some(why) = why {
            failures.push(observe_failure(format!("row {i} {} {why}", named(key))));
        }
        if failures.len() >= MAX_FAILURES {
            return failures;
        }
    }
    want.retain(|k, _| !seen.contains_key(k));
    let room = MAX_FAILURES - failures.len();
    failures.extend(want.iter().take(room).map(|(&k, &(row, _))| {
        observe_failure(format!("no row for input row {row} {}", named(k)))
    }));
    failures
}

/// Whether row `i` of `a` and `b` is bit-identical.
fn same_row(a: &ObservedRows, b: &ObservedRows, i: usize) -> bool {
    a.entity[i] == b.entity[i]
        && a.target[i] == b.target[i]
        && a.t[i] == b.t[i]
        && a.lo[i].to_bits() == b.lo[i].to_bits()
        && a.hi[i].to_bits() == b.hi[i].to_bits()
        && a.kind[i] == b.kind[i]
}

/// Two `observe` answers from the same seed, bit-identical (`to_bits`), or the first row that
/// differs. Both must have passed [`check_observed`]'s length check.
pub fn check_same(a: &ObservedRows, b: &ObservedRows) -> Option<GateFailure> {
    if !same_lengths(a) || !same_lengths(b) || a.t.len() != b.t.len() {
        return Some(observe_failure(format!(
            "two calls with the same seed answered {} and {} rows",
            a.t.len(),
            b.t.len()
        )));
    }
    let i = (0..a.t.len()).find(|&i| !same_row(a, b, i))?;
    let key = (&*a.entity[i], &*a.target[i].0, a.t[i]);
    let what = match a.kind[i] == b.kind[i] {
        true => "the bounds differ".to_string(),
        false => format!(
            "kind `{}` then `{}`",
            kind_name(a.kind[i]),
            kind_name(b.kind[i])
        ),
    };
    Some(observe_failure(format!(
        "two calls with the same seed differ at row {i} {}: {what}",
        named(key)
    )))
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
