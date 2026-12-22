//! What the transport checks beyond the `f64` columns: the typed columns (`i32`, `u8`,
//! dictionary strings; `oxy_decision_wire::typed`) both ways, and world mode
//! (Airdynamic §9.2).
//!
//! A batch whose header carries `world` is a world call:
//!
//! ```text
//! "world": { "cx": {"params": {…}, "seed": 9, "stage": "backfill", "settledThrough": 100},
//!            "args": [{"frame": "rows"}, {"cx": true}, {"string": "p1"}] }
//! ```
//!
//! The export is called with `args` in order: the frozen `cx`, a frame built from a
//! column group (its length is its columns' common length, which need not be
//! `shape.rows`: an `aux` frame may differ), or a string. It answers one frame of any
//! length up to [`WORLD_MAX_ANSWER_ROWS`], packed under the answer group
//! [`WORLD_ANSWER_GROUP`] with its `length` in the header.

use std::collections::BTreeMap;

use oxy_decision_wire::typed::{Dtype, TypedMap, TypedSpan, check_disjoint};
use oxy_decision_wire::wire::{BatchHeader, BatchShape, ColumnMap, RowKeys};
use serde::Deserialize;
use serde_json::value::RawValue;

/// The one group a world answer's columns go under.
pub(crate) const WORLD_ANSWER_GROUP: &str = "out";

/// The most rows a world answer may have (`observe` answers rows × targets).
pub(crate) const WORLD_MAX_ANSWER_ROWS: usize = 4_194_304;

/// A world call's `world` object, as the adapter writes it. The bootstrap reads `cx`; the
/// host only checks its shape.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorldCall {
    #[allow(dead_code)] // read by the module, through the bootstrap
    cx: WorldCx,
    args: Vec<WorldArg>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[allow(dead_code)] // read by the module, through the bootstrap
struct WorldCx {
    params: BTreeMap<String, Scalar>,
    seed: f64,
    stage: String,
    settled_through: f64,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
#[allow(dead_code)] // read by the module, through the bootstrap
enum Scalar {
    Bool(bool),
    Number(f64),
    Text(String),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
enum WorldArg {
    Cx(bool),
    Frame(String),
    String(#[allow(dead_code)] String),
}

/// A batch header read in one pass: [`BatchHeader`]'s fields (same serde attributes, no
/// `flatten`, which would buffer every value and build the batch from that copy), and its
/// `world` object kept as raw JSON for [`world_call`] (only that object is read again).
#[derive(Deserialize)]
pub(super) struct CallHeader {
    t: f64,
    shape: BatchShape,
    #[serde(default)]
    keys: Option<RowKeys>,
    columns: ColumnMap,
    #[serde(default)]
    typed: TypedMap,
    #[serde(default)]
    world: Option<Box<RawValue>>,
}

impl CallHeader {
    /// The batch, and the raw `world` object. An exhaustive literal: a new wire field is a
    /// compile error here, not a field silently dropped.
    pub(super) fn split(self) -> (BatchHeader, Option<Box<RawValue>>) {
        let Self {
            t,
            shape,
            keys,
            columns,
            typed,
            world,
        } = self;
        let batch = BatchHeader {
            t,
            shape,
            keys,
            columns,
            typed,
        };
        (batch, world)
    }
}

/// Whether the batch is a world call, after checking its `world` object against it.
pub(super) fn world_call(world: Option<&RawValue>, batch: &BatchHeader) -> Result<bool, String> {
    let call: Option<WorldCall> = world
        .map(|raw| serde_json::from_str(raw.get()))
        .transpose()
        .map_err(|e| format!("the batch's world call is not valid: {e}"))?;
    let Some(call) = call else {
        if !batch.typed.is_empty() {
            return Err("the batch carries typed columns, which only a world call reads".into());
        }
        return Ok(false);
    };
    for arg in &call.args {
        match arg {
            WorldArg::Cx(true) | WorldArg::String(_) => {}
            WorldArg::Cx(false) => {
                return Err("the world call's cx argument is `{\"cx\": true}`".into());
            }
            WorldArg::Frame(group) => {
                if !batch.columns.contains_key(group) && !batch.typed.contains_key(group) {
                    return Err(format!(
                        "the world call names frame `{group}`, which the batch does not carry"
                    ));
                }
            }
        }
    }
    let groups = batch.columns.keys().chain(batch.typed.keys());
    for group in groups {
        check_frame(group, batch)?;
    }
    Ok(true)
}

/// A world batch's group is a frame: no column named `length`, and every column of it,
/// `f64` and typed alike, the same length (the frame's).
fn check_frame(group: &str, batch: &BatchHeader) -> Result<(), String> {
    let f64s = batch.columns.get(group).into_iter().flatten();
    let lens = f64s.map(|(field, &[_, len])| (field, len));
    let typed = batch.typed.get(group).into_iter().flatten();
    let typed_lens = typed.map(|(field, span)| (field, span.len));
    let mut first: Option<(&String, usize)> = None;
    for (field, len) in lens.chain(typed_lens) {
        if field == "length" {
            return Err(format!("frame `{group}` has a column named `length`"));
        }
        match first {
            None => first = Some((field, len)),
            Some((other, n)) if n != len => {
                return Err(format!(
                    "frame `{group}`'s columns disagree on its length: {group}.{other} has {n} values, {group}.{field} {len}"
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// The bytes one typed column of `rows` values takes, its padding included.
pub(super) fn typed_bytes(dtype: Dtype, rows: usize) -> Option<usize> {
    match dtype {
        Dtype::U8 => rows.checked_next_multiple_of(4),
        Dtype::I32 | Dtype::Dict => rows.checked_mul(4),
    }
}

/// Check every typed column of a batch or an answer: named like a column, in no `f64`
/// column's place, 4-byte aligned, inside `data`, `rows` long (an answer's; a batch's
/// lengths are checked per frame), and every dictionary code in its dictionary (or `-1`).
pub(super) fn check_typed(
    columns: &ColumnMap,
    typed: &TypedMap,
    data: &[u8],
    rows: Option<usize>,
    rule: super::transport::NameRule,
) -> Result<(), String> {
    check_disjoint(columns, typed).map_err(|e| e.to_string())?;
    for (group, fields) in typed {
        super::transport::check_names(group, fields.keys(), rule)?;
        for (field, span) in fields {
            check_span(&format!("{group}.{field}"), span, data, rows)?;
        }
    }
    Ok(())
}

fn check_span(
    name: &str,
    span: &TypedSpan,
    data: &[u8],
    rows: Option<usize>,
) -> Result<(), String> {
    if let Some(rows) = rows
        && span.len != rows
    {
        return Err(format!(
            "{name} has {} values; the batch has {rows} rows",
            span.len
        ));
    }
    if span.byte_offset % 4 != 0 {
        return Err(format!(
            "{name} starts at byte {}, not on a 4-byte boundary",
            span.byte_offset
        ));
    }
    let width = if span.dtype == Dtype::U8 { 1 } else { 4 };
    let bytes = (span.len.checked_mul(width))
        .and_then(|n| n.checked_add(span.byte_offset))
        .and_then(|end| data.get(span.byte_offset..end))
        .ok_or_else(|| format!("{name} lies outside its buffer"))?;
    if span.dtype != Dtype::Dict {
        return Ok(());
    }
    let dict_len = span.dict.len();
    let codes = bytes
        .chunks_exact(4)
        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]));
    for (row, code) in codes.enumerate() {
        let known = code == -1 || usize::try_from(code).is_ok_and(|c| c < dict_len);
        if !known {
            return Err(format!(
                "{name} holds code {code} at row {row}, outside its {dict_len}-entry dictionary"
            ));
        }
    }
    Ok(())
}

/// An answer's typed columns lie end to end from where its `f64` section ends to the end
/// of the buffer, each padded as the packer pads it: every byte is one column's, and
/// copied once (DE-02).
pub(super) fn typed_tiles(typed: &TypedMap, start: usize, len: usize) -> Result<(), String> {
    let mut spans: Vec<(usize, Dtype, usize, String)> = (typed.iter())
        .flat_map(|(g, fields)| {
            (fields.iter()).map(move |(f, s)| (s.byte_offset, s.dtype, s.len, format!("{g}.{f}")))
        })
        .collect();
    spans.sort_by(|a, b| (a.0, &a.3).cmp(&(b.0, &b.3)));
    let mut end = start;
    for (offset, dtype, n, name) in spans {
        if offset != end {
            return Err(format!(
                "{name} starts at byte {offset}; the answer's typed columns lie end to end from byte {end}"
            ));
        }
        end = typed_bytes(dtype, n)
            .and_then(|b| offset.checked_add(b))
            .ok_or_else(|| format!("{name} lies outside the answer's buffer"))?;
    }
    if end != len {
        return Err(format!(
            "bytes {end}..{len} of the answer's buffer are not covered by any column"
        ));
    }
    Ok(())
}

/// A world answer's header: one group, [`WORLD_ANSWER_GROUP`], and a `length` of at most
/// [`WORLD_MAX_ANSWER_ROWS`]. Answers that length: every column must have that many values.
pub(super) fn check_world_answer(
    columns: &ColumnMap,
    typed: &TypedMap,
    length: Option<usize>,
) -> Result<usize, String> {
    let groups = columns.keys().chain(typed.keys());
    if let Some(group) = groups.into_iter().find(|g| *g != WORLD_ANSWER_GROUP) {
        return Err(format!(
            "a world answer's columns go under `{WORLD_ANSWER_GROUP}`, not `{group}`"
        ));
    }
    world_length(length)
}

fn world_length(length: Option<usize>) -> Result<usize, String> {
    match length {
        Some(n) if n <= WORLD_MAX_ANSWER_ROWS => Ok(n),
        Some(n) => Err(format!(
            "the answer has {n} rows; a world answer has at most {WORLD_MAX_ANSWER_ROWS}"
        )),
        None => Err("a world answer's header carries its length".into()),
    }
}

#[derive(Deserialize)]
struct LengthOnly {
    #[serde(default)]
    length: Option<usize>,
}

/// The rows a world answer's header declares, capped: what the op sizes its byte cap from.
pub(crate) fn world_answer_rows(header: &str) -> Result<usize, String> {
    let parsed: LengthOnly =
        serde_json::from_str(header).map_err(|e| format!("the answer header is not valid: {e}"))?;
    world_length(parsed.length)
}

#[cfg(test)]
mod tests {
    use oxy_decision_wire::wire::{AnswerBuilder, BatchBuilder};

    use super::super::transport::{answer_byte_cap, check_answer, check_batch};

    fn typed_answer() -> (String, Vec<u8>) {
        let mut a = AnswerBuilder::new();
        a.column("out", "lo", &[1.0, 2.0, 3.0])
            .typed_i32("out", "t", &[1, 2, 3])
            .typed_u8("out", "kind", &[0, 1, 2])
            .typed_dict("out", "series", &[Some("a"), None, Some("b")]);
        a.finish()
    }

    #[test]
    fn world_typed_answer_passes_and_its_cap_counts_typed_bytes() {
        let (header, data) = typed_answer();
        assert_eq!(check_answer(&header, &data, 3), Ok(()));
        // 1 f64 column × 3 rows × 8, then i32 12 + u8 4 (padded) + dict 12.
        assert_eq!(answer_byte_cap(&header, 3), Ok(24 + 12 + 4 + 12));
        assert_eq!(data.len(), 52);
    }

    #[test]
    fn world_typed_answer_refuses_bad_spans() {
        let (header, data) = typed_answer();
        let why = check_answer(&header, &data, 4).unwrap_err();
        assert!(why.contains("3 values"), "{why}");
        let shifted = header.replace(r#""byte_offset":24"#, r#""byte_offset":26"#);
        assert!(check_answer(&shifted, &data, 3).is_err());
        let mut bad = data.clone();
        let at = data.len() - 4;
        bad[at..].copy_from_slice(&5i32.to_le_bytes());
        let why = check_answer(&header, &bad, 3).unwrap_err();
        assert!(why.contains("dictionary"), "{why}");
        let mut long = data.clone();
        long.extend_from_slice(&[0; 4]);
        let why = check_answer(&header, &long, 3).unwrap_err();
        assert!(why.contains("not covered"), "{why}");
    }

    #[test]
    fn world_typed_answer_columns_may_not_alias() {
        let header = r#"{"columns":{},"typed":{"out":{"a":{"dtype":"i32","byte_offset":0,"len":1},"b":{"dtype":"i32","byte_offset":0,"len":1}}}}"#;
        assert!(check_answer(header, &[0; 4], 1).is_err());
    }

    #[test]
    fn world_typed_batch_is_checked_and_needs_a_world_call() {
        let mut b = BatchBuilder::new(0.0, 2);
        b.column("rows", "x", &[1.0, 2.0])
            .typed_i32("rows", "t", &[1, 2]);
        let (header, data) = b.finish();
        let why = check_batch(&header, &data).unwrap_err();
        assert!(why.contains("world call"), "{why}");
        let mut v: serde_json::Value = serde_json::from_str(&header).unwrap();
        v["world"] = serde_json::json!({
            "cx": { "params": {}, "seed": 1, "stage": "s", "settledThrough": 0 },
            "args": [{ "frame": "rows" }]
        });
        let world = v.to_string();
        assert!(check_batch(&world, &data).is_ok());
        assert!(check_batch(&world, &data[..data.len() - 4]).is_err());
    }

    /// The header is read once; its `world` object keeps its own error, and a null `world`
    /// is no world call.
    #[test]
    fn one_parse_keeps_the_world_call_answers() {
        let mut b = BatchBuilder::new(0.0, 2);
        b.column("rows", "x", &[1.0, 2.0]);
        let (header, data) = b.finish();
        let mut v: serde_json::Value = serde_json::from_str(&header).unwrap();
        v["world"] = serde_json::Value::Null;
        assert!(check_batch(&v.to_string(), &data).is_ok());
        v["world"] = serde_json::json!({ "cx": {}, "args": [] });
        let why = check_batch(&v.to_string(), &data).unwrap_err();
        assert!(
            why.starts_with("the batch's world call is not valid"),
            "{why}"
        );
        let why = check_batch(r#"{"t":0,"world":{}}"#, &[]).unwrap_err();
        assert!(why.starts_with("the batch header is not valid"), "{why}");
    }

    #[test]
    fn world_batch_group_columns_must_agree_on_length() {
        let mut b = BatchBuilder::new(0.0, 2);
        b.column("rows", "x", &[1.0, 2.0])
            .typed_i32("rows", "t", &[1, 2, 3]);
        let (header, data) = b.finish();
        let mut v: serde_json::Value = serde_json::from_str(&header).unwrap();
        v["world"] = serde_json::json!({
            "cx": { "params": {}, "seed": 1, "stage": "s", "settledThrough": 0 },
            "args": [{ "frame": "rows" }]
        });
        let why = check_batch(&v.to_string(), &data).unwrap_err();
        assert!(why.contains("disagree"), "{why}");
    }

    #[test]
    fn world_answer_rows_are_its_own_length_capped() {
        use super::{WORLD_MAX_ANSWER_ROWS, world_answer_rows};
        assert_eq!(world_answer_rows(r#"{"length":6,"columns":{}}"#), Ok(6));
        let over = format!(
            r#"{{"length":{},"columns":{{}}}}"#,
            WORLD_MAX_ANSWER_ROWS + 1
        );
        assert!(world_answer_rows(&over).is_err());
        assert!(world_answer_rows(r#"{"columns":{}}"#).is_err());
    }
}
