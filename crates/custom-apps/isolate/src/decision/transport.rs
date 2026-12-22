//! The columnar transport between the engine and a decision module (ruling
//! R-a3): one packed little-endian `f64` buffer plus a JSON header naming each
//! column's `[offset, len]`, in both directions.
//!
//! Offsets and lengths count **`f64` elements**, not bytes. The module sees
//! each column as a `Float64Array` view (`subarray`) over one buffer, so no
//! value is ever serialized one at a time.
//!
//! ```text
//! into the module   {"t":3,"shape":{"rows":4,…},"columns":{"state":{"s":[0,4]},"history":{"sales":[4,28]}}}
//! out of the module {"columns":{"action":{"x":[0,4]}}}
//! ```
//!
//! An answer's every column has exactly `shape.rows` values (one per batch
//! row) and none is `NaN`; `check_answer_in` is the authority on that, not the
//! module's own packing.
//!
//! The format itself (headers, packer, decoder) is written once, in
//! `oxy_decision_wire::wire`, which the engine's codec packs with
//! too; this module adds what only the isolate checks. Typed columns (after
//! the `f64` section) and world mode are checked in `world_transport`.

use std::collections::BTreeMap;

use oxy_decision_wire::typed::{TypedMap, f64_section};
pub use oxy_decision_wire::wire::{
    AnswerHeader, BatchBuilder, BatchHeader, BatchShape, ColumnMap, Columns, RowKeys,
    decode_columns,
};
use oxy_decision_wire::wire::{f64_values, span, whole_f64s};
use serde::Deserialize;

use super::seed::RowDraws;
use super::world_transport::{
    CallHeader, check_typed, check_world_answer, typed_bytes, typed_tiles, world_call,
};

/// The most columns one answer may name. A policy or `businessLogic` answers one column per
/// action, output or state field; far fewer than this.
pub(crate) const MAX_ANSWER_COLUMNS: usize = 1024;

/// Names the batch object already uses for itself.
const RESERVED_GROUPS: [&str; 3] = ["t", "shape", "random"];

/// What the isolate needs from a batch header before calling the module.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct BatchFacts {
    pub t: f64,
    pub rows: usize,
    pub keys: Option<RowKeys>,
}

/// [`check_call`]'s facts alone.
#[cfg(test)]
pub(super) fn check_batch(header: &str, data: &[u8]) -> Result<BatchFacts, String> {
    check_call(header, data).map(|(facts, _)| facts)
}

/// Check a batch the engine is about to send: the header parses, every name is
/// a plain identifier (a world call's fields may be dotted, [`NameRule`]), and every column lies inside the buffer (typed ones
/// too, `world_transport`). Answers its facts and whether it is a world call.
pub(super) fn check_call(header: &str, data: &[u8]) -> Result<(BatchFacts, bool), String> {
    let call: CallHeader =
        serde_json::from_str(header).map_err(|e| format!("the batch header is not valid: {e}"))?;
    let (parsed, world) = call.split();
    let n = whole_f64s(f64_section(&parsed.typed, data))?;
    check_typed_groups(&parsed.typed)?;
    let world = world_call(world.as_deref(), &parsed)?;
    let rule = NameRule::of(world);
    check_typed(&parsed.columns, &parsed.typed, data, None, rule)?;
    for (group, fields) in &parsed.columns {
        if RESERVED_GROUPS.contains(&group.as_str()) {
            return Err(format!(
                "the batch names a column group `{group}`, which is reserved"
            ));
        }
        check_names(group, fields.keys(), rule)?;
        for (field, &[offset, len]) in fields {
            if offset.checked_add(len).is_none_or(|end| end > n) {
                return Err(format!(
                    "the batch column {group}.{field} lies outside its buffer"
                ));
            }
        }
    }
    if let Some(keys) = &parsed.keys {
        check_keys(keys, &parsed.shape)?;
    }
    let facts = BatchFacts {
        t: parsed.t,
        rows: parsed.shape.rows,
        keys: parsed.keys,
    };
    Ok((facts, world))
}

/// A typed column group is no more reserved than an `f64` one.
fn check_typed_groups(typed: &TypedMap) -> Result<(), String> {
    match typed.keys().find(|g| RESERVED_GROUPS.contains(&g.as_str())) {
        Some(group) => Err(format!(
            "the batch names a column group `{group}`, which is reserved"
        )),
        None => Ok(()),
    }
}

/// The row keys tile the rows (`rows = candidates × scenarios × entities`)
/// and agree with the shape's counts where it gives them.
fn check_keys(keys: &RowKeys, shape: &BatchShape) -> Result<(), String> {
    let (entities, scenarios) = (keys.entities.len(), keys.scenarios.len());
    for (name, n) in [("entities", entities), ("scenarios", scenarios)] {
        if let Some(said) = shape.extra.get(name)
            && said.as_u64() != Some(n as u64)
        {
            return Err(format!(
                "the batch's shape says {said} {name}; its row keys name {n}"
            ));
        }
    }
    let per = entities * scenarios;
    let tiles = if per == 0 {
        shape.rows == 0
    } else {
        shape.rows % per == 0
    };
    if !tiles {
        return Err(format!(
            "the batch's row keys ({entities} entities × {scenarios} scenarios) do not tile its {} rows",
            shape.rows
        ));
    }
    Ok(())
}

/// [`check_answer_in`] for a decision (not a world) call.
#[cfg(test)]
pub(super) fn check_answer(header: &str, data: &[u8], rows: usize) -> Result<(), String> {
    check_answer_in(header, data, rows, false)
}

/// A world answer's header: an [`AnswerHeader`] and its frame's `length`.
#[derive(Deserialize)]
struct WorldAnswerHeader {
    #[serde(flatten)]
    header: AnswerHeader,
    #[serde(default)]
    length: Option<usize>,
}

/// Check what a module answered: at most [`MAX_ANSWER_COLUMNS`] columns, one
/// value per row in each, laid end to end over the whole buffer (DE-02: each
/// column is copied out once, so columns sharing values, or a buffer longer
/// than its columns, would make the host copy more than the module sent), and
/// no `NaN` in an `f64` column. Typed columns follow the `f64` section, end to
/// end. For a `world` call, also the answer's one group and its `length`
/// (`world_transport`).
pub(super) fn check_answer_in(
    header: &str,
    data: &[u8],
    mut rows: usize,
    world: bool,
) -> Result<(), String> {
    let invalid = |e: serde_json::Error| format!("the answer header is not valid: {e}");
    let parsed = if world {
        let full: WorldAnswerHeader = serde_json::from_str(header).map_err(invalid)?;
        let h = &full.header;
        rows = check_world_answer(&h.columns, &h.typed, full.length)?;
        full.header
    } else {
        serde_json::from_str::<AnswerHeader>(header).map_err(invalid)?
    };
    column_count(&parsed)?;
    let section = f64_section(&parsed.typed, data);
    let values = f64_values(section)?;
    tiles(&parsed, values.len())?;
    let rule = NameRule::of(world);
    check_typed(&parsed.columns, &parsed.typed, data, Some(rows), rule)?;
    typed_tiles(&parsed.typed, section.len(), data.len())?;
    for (group, fields) in &parsed.columns {
        check_names(group, fields.keys(), rule)?;
        for (field, &[offset, len]) in fields {
            if len != rows {
                return Err(format!(
                    "{group}.{field} has {len} values; the batch has {rows} rows"
                ));
            }
            let column = span(&values, offset, len)
                .ok_or_else(|| format!("{group}.{field} lies outside the answer's buffer"))?;
            if let Some(row) = column.iter().position(|v| v.is_nan()) {
                return Err(format!("{group}.{field} is NaN at row {row}"));
            }
        }
    }
    Ok(())
}

/// At most [`MAX_ANSWER_COLUMNS`] columns, typed ones included.
fn column_count(parsed: &AnswerHeader) -> Result<usize, String> {
    let f64s: usize = parsed.columns.values().map(BTreeMap::len).sum();
    let columns = f64s + parsed.typed.values().map(BTreeMap::len).sum::<usize>();
    if columns > MAX_ANSWER_COLUMNS {
        return Err(format!(
            "the answer names {columns} columns; an answer may name at most {MAX_ANSWER_COLUMNS}"
        ));
    }
    Ok(columns)
}

/// The columns' spans, in offset order, start at 0, never overlap and end at
/// the buffer's end: every value is one column's, and copied once.
fn tiles(parsed: &AnswerHeader, len: usize) -> Result<(), String> {
    let mut spans: Vec<(usize, usize, String)> = (parsed.columns.iter())
        .flat_map(|(g, fields)| {
            fields
                .iter()
                .map(move |(f, &[o, n])| (o, n, format!("{g}.{f}")))
        })
        .collect();
    spans.sort();
    let mut end = 0usize;
    for (offset, n, name) in spans {
        if offset < end {
            return Err(format!("{name} overlaps another column of the answer"));
        }
        if offset > end {
            return Err(format!(
                "values {end}..{offset} of the answer's buffer are not covered by any column"
            ));
        }
        end = offset
            .checked_add(n)
            .ok_or_else(|| format!("{name} lies outside the answer's buffer"))?;
    }
    if end < len {
        return Err(format!(
            "values {end}..{len} of the answer's buffer are not covered by any column"
        ));
    }
    Ok(())
}

/// Which column names a call may use. A group is always a plain identifier; a field is one
/// too in a decision batch, and in a world call may be a dotted path of them (a semantic
/// member, `sales.units`, read by the module as `rows["sales.units"]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NameRule {
    Plain,
    World,
}

impl NameRule {
    pub(super) fn of(world: bool) -> Self {
        if world { Self::World } else { Self::Plain }
    }

    fn allows(self, field: &str) -> bool {
        match self {
            NameRule::Plain => is_name(field),
            NameRule::World => is_world_field(field),
        }
    }
}

pub(super) fn check_names<'a>(
    group: &str,
    fields: impl Iterator<Item = &'a String>,
    rule: NameRule,
) -> Result<(), String> {
    if !is_name(group) {
        return Err(format!("`{group}` is not a column group name"));
    }
    for field in fields {
        if !rule.allows(field) {
            return Err(format!("`{group}.{field}` is not a column name"));
        }
    }
    Ok(())
}

/// Segments a world frame's field may not hold anywhere: what reaches an object's prototype.
const WORLD_RESERVED_SEGMENTS: [&str; 3] = ["__proto__", "constructor", "prototype"];

/// The one whole name a world frame's field may not be: the frame's own `length`. A member
/// ending in it (`trips.length`) is a flat key on the frame, so it collides with nothing.
const WORLD_RESERVED_NAME: &str = "length";

/// A dotted path of identifiers (`^[A-Za-z_$][A-Za-z0-9_$]*(\.[A-Za-z_$][A-Za-z0-9_$]*)*$`),
/// not [`WORLD_RESERVED_NAME`] whole and no segment in [`WORLD_RESERVED_SEGMENTS`].
fn is_world_field(s: &str) -> bool {
    s != WORLD_RESERVED_NAME
        && s.split('.')
            .all(|seg| is_name(seg) && !WORLD_RESERVED_SEGMENTS.contains(&seg))
}

/// A JS identifier made of ASCII letters, digits, `_` and `$`, and not one
/// that names an object's prototype.
fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$');
    first_ok && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') && s != "__proto__"
}

/// The most bytes an answer whose header is `header` may carry: its declared
/// `f64` columns × `rows` × 8, plus each typed column's `rows` values (padded
/// as the packer pads them). Checked by the op before it copies the module's
/// buffer, so a module cannot make the host copy more than it declared.
pub(crate) fn answer_byte_cap(header: &str, rows: usize) -> Result<usize, String> {
    let parsed: AnswerHeader =
        serde_json::from_str(header).map_err(|e| format!("the answer header is not valid: {e}"))?;
    column_count(&parsed)?;
    let too_big = || "the answer header declares more than can be addressed".to_string();
    let f64s: usize = parsed.columns.values().map(BTreeMap::len).sum();
    let mut cap = (f64s.checked_mul(rows))
        .and_then(|n| n.checked_mul(8))
        .ok_or_else(too_big)?;
    for span in parsed.typed.values().flat_map(BTreeMap::values) {
        cap = typed_bytes(span.dtype, rows)
            .and_then(|b| cap.checked_add(b))
            .ok_or_else(too_big)?;
    }
    Ok(cap)
}

/// The op state of one batched call: what the module collects, once each,
/// and what it hands back.
#[derive(Default)]
pub(crate) struct DecisionIo {
    pub header: Option<String>,
    pub columns: Option<Vec<u8>>,
    /// The batch's `shape.rows`, which bounds the answer's size.
    pub rows: usize,
    /// A world call: its answer's size is bounded by the answer's own `length`
    /// (`world_transport::world_answer_rows`) instead.
    pub world: bool,
    pub answer: Option<(String, Vec<u8>)>,
    /// What `batch.random(row)` is seeded from: `None` when the batch named no
    /// row keys, and taken by the first draw.
    pub draws: Option<RowDraws>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_field_refuses_length_whole_and_proto_names_anywhere() {
        for ok in ["trips.length", "length2", "sales.units", "a.lengths"] {
            assert!(is_world_field(ok), "{ok}");
        }
        for bad in [
            "length",
            "a.constructor",
            "constructor",
            "__proto__.x",
            "a.prototype",
            "a..b",
        ] {
            assert!(!is_world_field(bad), "{bad}");
        }
    }

    #[test]
    fn decision_batch_header_round_trips_through_the_checks() {
        let mut b = BatchBuilder::new(2.0, 2);
        b.shape("entities", serde_json::json!(2))
            .column("state", "s", &[1.0, 2.0])
            .column("history", "sales", &[1.0, 2.0, 3.0, 4.0]);
        let (header, data) = b.finish();
        assert_eq!(
            check_batch(&header, &data),
            Ok(BatchFacts {
                t: 2.0,
                rows: 2,
                keys: None
            })
        );
        let parsed: BatchHeader = serde_json::from_str(&header).unwrap();
        assert_eq!(parsed.columns["history"]["sales"], [2, 4]);
        assert_eq!(parsed.shape.extra["entities"], 2);
    }

    #[test]
    fn decision_batch_refuses_out_of_bounds_and_reserved_names() {
        let header = r#"{"t":0,"shape":{"rows":1},"columns":{"state":{"s":[0,2]}}}"#;
        assert!(
            check_batch(header, &[0u8; 8])
                .unwrap_err()
                .contains("outside")
        );
        let header = r#"{"t":0,"shape":{"rows":1},"columns":{"shape":{"s":[0,1]}}}"#;
        assert!(
            check_batch(header, &[0u8; 8])
                .unwrap_err()
                .contains("reserved")
        );
        let header = r#"{"t":0,"shape":{"rows":1},"columns":{"state":{"a-b":[0,1]}}}"#;
        assert!(
            check_batch(header, &[0u8; 8])
                .unwrap_err()
                .contains("not a column name")
        );
        assert!(
            check_batch(header, &[0u8; 7])
                .unwrap_err()
                .contains("whole number")
        );
    }

    /// Dotted field names are a world call's alone: a decision batch and answer keep the
    /// plain identifier rule.
    #[test]
    fn decision_batch_refuses_a_dotted_name() {
        let header = r#"{"t":0,"shape":{"rows":1},"columns":{"state":{"sales.units":[0,1]}}}"#;
        let why = check_batch(header, &[0u8; 8]).unwrap_err();
        assert!(why.contains("not a column name"), "{why}");
        let answer = r#"{"columns":{"action":{"a.b":[0,1]}}}"#;
        let why = check_answer_in(answer, &[0u8; 8], 1, false).unwrap_err();
        assert!(why.contains("not a column name"), "{why}");
    }

    #[test]
    fn decision_batch_refuses_row_keys_that_do_not_name_its_rows() {
        let keyed = |rows: usize, entities: usize, keys: (&[&str], &[u32])| {
            let mut b = BatchBuilder::new(0.0, rows);
            b.shape("entities", entities.into()).keys(
                &keys.0.iter().map(|e| e.to_string()).collect::<Vec<_>>(),
                keys.1,
            );
            b.finish()
        };
        let (header, data) = keyed(4, 2, (&["a", "b"], &[0]));
        assert_eq!(
            check_batch(&header, &data).unwrap().keys.unwrap().scenarios,
            [0]
        );
        let (header, data) = keyed(3, 2, (&["a", "b"], &[0]));
        assert!(
            check_batch(&header, &data)
                .unwrap_err()
                .contains("do not tile")
        );
        let (header, data) = keyed(4, 4, (&["a", "b"], &[0]));
        assert!(
            check_batch(&header, &data)
                .unwrap_err()
                .contains("says 4 entities")
        );
        let (header, data) = keyed(2, 2, (&[], &[]));
        assert!(
            check_batch(&header, &data)
                .unwrap_err()
                .contains("says 2 entities")
        );
        let header = r#"{"t":0,"shape":{"rows":1},"columns":{"random":{"x":[0,1]}}}"#;
        assert!(
            check_batch(header, &[0u8; 8])
                .unwrap_err()
                .contains("reserved")
        );
    }

    #[test]
    fn decision_answer_check_names_length_and_nan() {
        let (header, data) = {
            let mut b = BatchBuilder::new(0.0, 0);
            b.column("action", "x", &[1.0, f64::NAN]);
            b.finish()
        };
        let answer = serde_json::json!({ "columns": serde_json::from_str::<BatchHeader>(&header).unwrap().columns }).to_string();
        assert_eq!(
            check_answer(&answer, &data, 3).unwrap_err(),
            "action.x has 2 values; the batch has 3 rows"
        );
        assert_eq!(
            check_answer(&answer, &data, 2).unwrap_err(),
            "action.x is NaN at row 1"
        );
    }

    fn values(n: usize) -> Vec<u8> {
        (0..n).flat_map(|i| (i as f64).to_le_bytes()).collect()
    }

    /// DE-02: columns aliasing one span made the decoder copy the same values once per
    /// column, so a small buffer could cost the host hundreds of MB.
    #[test]
    fn decision_answer_columns_may_not_share_values() {
        let header = r#"{"columns":{"a":{"x":[0,2],"y":[0,2]}}}"#;
        let why = check_answer(header, &values(2), 2).unwrap_err();
        assert!(why.contains("overlap"), "{why}");
        let partly = r#"{"columns":{"a":{"x":[0,2],"y":[1,2]}}}"#;
        assert!(check_answer(partly, &values(3), 2).is_err());
    }

    #[test]
    fn decision_answer_columns_cover_the_whole_buffer() {
        let header = r#"{"columns":{"a":{"x":[0,2]}}}"#;
        let why = check_answer(header, &values(4), 2).unwrap_err();
        assert!(why.contains("not covered"), "{why}");
        let gap = r#"{"columns":{"a":{"x":[0,2],"y":[3,2]}}}"#;
        assert!(check_answer(gap, &values(5), 2).is_err());
        // Contiguous columns in any order of the header are fine.
        let ok = r#"{"columns":{"a":{"y":[0,2]},"b":{"x":[2,2]}}}"#;
        assert_eq!(check_answer(ok, &values(4), 2), Ok(()));
    }

    #[test]
    fn decision_answer_column_count_is_capped() {
        let n = MAX_ANSWER_COLUMNS + 1;
        let fields: Vec<String> = (0..n).map(|i| format!(r#""c{i}":[{i},1]"#)).collect();
        let header = format!(r#"{{"columns":{{"a":{{{}}}}}}}"#, fields.join(","));
        let why = check_answer(&header, &values(n), 1).unwrap_err();
        assert!(why.contains("columns"), "{why}");
        assert!(answer_byte_cap(&header, 1).is_err());
    }

    #[test]
    fn decision_answer_byte_cap_counts_declared_columns() {
        let header = r#"{"columns":{"a":{"x":[0,4],"y":[4,4]},"b":{"z":[8,4]}}}"#;
        assert_eq!(answer_byte_cap(header, 4), Ok(3 * 4 * 8));
        assert!(answer_byte_cap("nope", 4).is_err());
    }
}
