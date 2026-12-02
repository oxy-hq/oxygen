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
//! row) and none is `NaN`; [`check_answer`] is the authority on that, not the
//! module's own packing.
//!
//! The format itself (headers, packer, decoder) is written once, in
//! `oxy_decision_wire::wire`, which the engine's codec packs with
//! too; this module adds what only the isolate checks.

use std::collections::BTreeMap;

pub use oxy_decision_wire::wire::{
    AnswerHeader, BatchBuilder, BatchHeader, BatchShape, ColumnMap, Columns, RowKeys,
    decode_columns,
};
use oxy_decision_wire::wire::{f64_values, span, whole_f64s};

use super::seed::RowDraws;

/// Names the batch object already uses for itself.
const RESERVED_GROUPS: [&str; 3] = ["t", "shape", "random"];

/// What the isolate needs from a batch header before calling the module.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct BatchFacts {
    pub t: f64,
    pub rows: usize,
    pub keys: Option<RowKeys>,
}

/// Check a batch the engine is about to send: the header parses, every name is
/// a plain identifier, and every column lies inside the buffer.
pub(super) fn check_batch(header: &str, data: &[u8]) -> Result<BatchFacts, String> {
    let parsed: BatchHeader =
        serde_json::from_str(header).map_err(|e| format!("the batch header is not valid: {e}"))?;
    let n = whole_f64s(data)?;
    for (group, fields) in &parsed.columns {
        if RESERVED_GROUPS.contains(&group.as_str()) {
            return Err(format!(
                "the batch names a column group `{group}`, which is reserved"
            ));
        }
        check_names(group, fields.keys())?;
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
    Ok(BatchFacts {
        t: parsed.t,
        rows: parsed.shape.rows,
        keys: parsed.keys,
    })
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

/// Check what a module answered: one value per row in every column, inside
/// the buffer, and no `NaN`.
pub(super) fn check_answer(header: &str, data: &[u8], rows: usize) -> Result<(), String> {
    let parsed: AnswerHeader =
        serde_json::from_str(header).map_err(|e| format!("the answer header is not valid: {e}"))?;
    let values = f64_values(data)?;
    for (group, fields) in &parsed.columns {
        check_names(group, fields.keys())?;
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

fn check_names<'a>(group: &str, fields: impl Iterator<Item = &'a String>) -> Result<(), String> {
    if !is_name(group) {
        return Err(format!("`{group}` is not a column group name"));
    }
    for field in fields {
        if !is_name(field) {
            return Err(format!("`{group}.{field}` is not a column name"));
        }
    }
    Ok(())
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
/// columns × `rows` × 8. Checked by the op before it copies the module's
/// buffer, so a module cannot make the host copy more than it declared.
pub(crate) fn answer_byte_cap(header: &str, rows: usize) -> Result<usize, String> {
    let parsed: AnswerHeader =
        serde_json::from_str(header).map_err(|e| format!("the answer header is not valid: {e}"))?;
    let columns: usize = parsed.columns.values().map(BTreeMap::len).sum();
    columns
        .checked_mul(rows)
        .and_then(|n| n.checked_mul(8))
        .ok_or_else(|| "the answer header declares more than can be addressed".to_string())
}

/// The op state of one batched call: what the module collects, once each,
/// and what it hands back.
#[derive(Default)]
pub(crate) struct DecisionIo {
    pub header: Option<String>,
    pub columns: Option<Vec<u8>>,
    /// The batch's `shape.rows`, which bounds the answer's size.
    pub rows: usize,
    pub answer: Option<(String, Vec<u8>)>,
    /// What `batch.random(row)` is seeded from: `None` when the batch named no
    /// row keys, and taken by the first draw.
    pub draws: Option<RowDraws>,
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn decision_answer_byte_cap_counts_declared_columns() {
        let header = r#"{"columns":{"a":{"x":[0,4],"y":[4,4]},"b":{"z":[8,4]}}}"#;
        assert_eq!(answer_byte_cap(header, 4), Ok(3 * 4 * 8));
        assert!(answer_byte_cap("nope", 4).is_err());
    }
}
