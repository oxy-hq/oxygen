//! Typed columns: `i32`, `u8` and dictionary-string columns beside the wire's `f64` ones.
//!
//! The typed bytes follow the `f64` section (which ends on a multiple of 8). Each column
//! starts on a 4-byte boundary at an absolute `byte_offset` into the whole buffer; a `u8`
//! column is zero-padded after to the next boundary. A dictionary column stores `i32` codes
//! (`len` of them, one per row) into `dict`; `-1` is null.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::wire::ColumnMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dtype {
    I32,
    U8,
    Dict,
}

/// Where one typed column lies in the buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedSpan {
    pub dtype: Dtype,
    /// Absolute, in bytes; a multiple of 4.
    pub byte_offset: usize,
    /// Elements: values for `i32`/`u8`, rows (codes) for a dictionary.
    pub len: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dict: Vec<String>,
}

/// `group → field → span`.
pub type TypedMap = BTreeMap<String, BTreeMap<String, TypedSpan>>;

/// A decoded typed column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypedColumn {
    I32(Vec<i32>),
    U8(Vec<u8>),
    Dict(DictColumn),
}

/// A decoded dictionary column: one code per row into `dict` (`-1` is null), and each
/// distinct string once. Rows share their entry's `Arc`, so a long column of one repeated
/// string holds that string once, not once per row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictColumn {
    /// Every code is `-1` or an index into `dict` (checked at decode).
    pub codes: Vec<i32>,
    pub dict: Vec<Arc<str>>,
}

impl DictColumn {
    pub fn len(&self) -> usize {
        self.codes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.codes.is_empty()
    }

    /// Row `row`'s string, `None` for a null.
    pub fn get(&self, row: usize) -> Option<&Arc<str>> {
        let code = usize::try_from(self.codes[row]).ok()?;
        Some(&self.dict[code])
    }

    /// Every row's string, `None` for a null; each a clone of its entry's `Arc`.
    pub fn rows(&self) -> impl Iterator<Item = Option<Arc<str>>> + '_ {
        (0..self.len()).map(|r| self.get(r).cloned())
    }

    /// Every row as an owned string (tests and small columns).
    pub fn to_strings(&self) -> Vec<Option<String>> {
        (0..self.len())
            .map(|r| self.get(r).map(|s| s.to_string()))
            .collect()
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WireError {
    #[error("{group}.{field} is in both the f64 columns and the typed columns")]
    Duplicate { group: String, field: String },
    #[error("typed column {group}.{field} lies outside the buffer")]
    TypedOutOfBuffer { group: String, field: String },
    #[error("typed column {group}.{field} starts at byte {offset}, not on a 4-byte boundary")]
    Misaligned {
        group: String,
        field: String,
        offset: usize,
    },
    #[error(
        "typed column {group}.{field} holds code {code}, outside its {dict_len}-entry dictionary"
    )]
    CodeOutOfDict {
        group: String,
        field: String,
        code: i32,
        dict_len: usize,
    },
}

/// Refuse a `group.field` named in both sections.
pub fn check_disjoint(columns: &ColumnMap, typed: &TypedMap) -> Result<(), WireError> {
    for (group, fields) in typed {
        let Some(f64s) = columns.get(group) else {
            continue;
        };
        if let Some(field) = fields.keys().find(|f| f64s.contains_key(*f)) {
            return Err(WireError::Duplicate {
                group: group.clone(),
                field: field.clone(),
            });
        }
    }
    Ok(())
}

/// The `f64` section of `data`: everything before the first typed column.
pub fn f64_section<'a>(typed: &TypedMap, data: &'a [u8]) -> &'a [u8] {
    let end = typed
        .values()
        .flat_map(BTreeMap::values)
        .map(|s| s.byte_offset)
        .min()
        .map_or(data.len(), |o| o.min(data.len()));
    &data[..end]
}

/// Typed columns being packed; offsets are relative to the section until [`Self::finish`].
#[derive(Debug, Default)]
pub(crate) struct TypedPacker {
    spans: TypedMap,
    bytes: Vec<u8>,
}

impl TypedPacker {
    fn put(&mut self, group: &str, field: &str, span: TypedSpan) {
        self.spans
            .entry(group.to_string())
            .or_default()
            .insert(field.to_string(), span);
    }

    pub(crate) fn i32s(&mut self, group: &str, field: &str, values: &[i32]) {
        let byte_offset = self.bytes.len();
        for v in values {
            self.bytes.extend_from_slice(&v.to_le_bytes());
        }
        let span = TypedSpan {
            dtype: Dtype::I32,
            byte_offset,
            len: values.len(),
            dict: Vec::new(),
        };
        self.put(group, field, span);
    }

    pub(crate) fn u8s(&mut self, group: &str, field: &str, values: &[u8]) {
        let byte_offset = self.bytes.len();
        self.bytes.extend_from_slice(values);
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        let span = TypedSpan {
            dtype: Dtype::U8,
            byte_offset,
            len: values.len(),
            dict: Vec::new(),
        };
        self.put(group, field, span);
    }

    pub(crate) fn dict(&mut self, group: &str, field: &str, values: &[Option<&str>]) {
        let byte_offset = self.bytes.len();
        let mut dict: Vec<String> = Vec::new();
        let mut index: HashMap<&str, i32> = HashMap::new();
        for v in values {
            let code = match v {
                None => -1,
                Some(s) => *index.entry(s).or_insert_with(|| {
                    let code = i32::try_from(dict.len())
                        .expect("a dictionary column holds at most i32::MAX distinct strings");
                    dict.push((*s).to_string());
                    code
                }),
            };
            self.bytes.extend_from_slice(&code.to_le_bytes());
        }
        let span = TypedSpan {
            dtype: Dtype::Dict,
            byte_offset,
            len: values.len(),
            dict,
        };
        self.put(group, field, span);
    }

    /// The spans with absolute offsets, and the bytes to append after the `f64` section.
    pub(crate) fn finish(mut self, f64_bytes: usize) -> (TypedMap, Vec<u8>) {
        for span in self.spans.values_mut().flat_map(BTreeMap::values_mut) {
            span.byte_offset += f64_bytes;
        }
        (self.spans, self.bytes)
    }
}

fn read_i32s(bytes: &[u8]) -> Vec<i32> {
    bytes
        .chunks_exact(4)
        .map(|c| i32::from_le_bytes(c.try_into().expect("a 4-byte chunk")))
        .collect()
}

fn decode_span(
    group: &str,
    field: &str,
    span: &TypedSpan,
    data: &[u8],
) -> Result<TypedColumn, WireError> {
    let out = || WireError::TypedOutOfBuffer {
        group: group.to_string(),
        field: field.to_string(),
    };
    if span.byte_offset % 4 != 0 {
        return Err(WireError::Misaligned {
            group: group.to_string(),
            field: field.to_string(),
            offset: span.byte_offset,
        });
    }
    let width = if span.dtype == Dtype::U8 { 1 } else { 4 };
    let end = span
        .len
        .checked_mul(width)
        .and_then(|n| n.checked_add(span.byte_offset))
        .ok_or_else(out)?;
    let bytes = data.get(span.byte_offset..end).ok_or_else(out)?;
    match span.dtype {
        Dtype::U8 => Ok(TypedColumn::U8(bytes.to_vec())),
        Dtype::I32 => Ok(TypedColumn::I32(read_i32s(bytes))),
        Dtype::Dict => decode_dict(group, field, span, bytes),
    }
}

/// Codes checked against the dictionary, which is copied once (not per row).
fn decode_dict(
    group: &str,
    field: &str,
    span: &TypedSpan,
    bytes: &[u8],
) -> Result<TypedColumn, WireError> {
    let codes = read_i32s(bytes);
    let in_dict =
        |code: i32| code == -1 || usize::try_from(code).is_ok_and(|i| i < span.dict.len());
    if let Some(&code) = codes.iter().find(|&&c| !in_dict(c)) {
        return Err(WireError::CodeOutOfDict {
            group: group.to_string(),
            field: field.to_string(),
            code,
            dict_len: span.dict.len(),
        });
    }
    let dict = span.dict.iter().map(|s| Arc::from(s.as_str())).collect();
    Ok(TypedColumn::Dict(DictColumn { codes, dict }))
}

/// Every typed column `header_typed` names, read out of `data` (the whole buffer).
pub fn decode_typed(
    header_typed: &TypedMap,
    data: &[u8],
) -> Result<BTreeMap<String, BTreeMap<String, TypedColumn>>, WireError> {
    let mut out = BTreeMap::new();
    for (group, fields) in header_typed {
        let mut decoded = BTreeMap::new();
        for (field, span) in fields {
            decoded.insert(field.clone(), decode_span(group, field, span, data)?);
        }
        out.insert(group.clone(), decoded);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{AnswerBuilder, BatchBuilder, decode_batch, decode_columns};
    use proptest::prelude::*;

    fn built() -> (String, Vec<u8>) {
        let mut b = BatchBuilder::new(0.0, 4);
        b.column("state", "s", &[1.0, 2.0, 3.0])
            .typed_i32("t", "i", &[1, -2, 3])
            .typed_u8("t", "u", &[7, 8, 9])
            .typed_dict("t", "d", &[Some("a"), None, Some("a"), Some("b")]);
        b.finish()
    }

    fn typed_of(header: &str) -> TypedMap {
        serde_json::from_str::<crate::wire::BatchHeader>(header)
            .unwrap()
            .typed
    }

    fn dict_strings(c: &TypedColumn) -> Vec<Option<String>> {
        match c {
            TypedColumn::Dict(d) => d.to_strings(),
            other => panic!("not a dictionary column: {other:?}"),
        }
    }

    #[test]
    fn a_long_repeated_series_decodes_without_per_row_copies() {
        let long = "s".repeat(1024);
        let values: Vec<Option<&str>> = (0..10_000)
            .map(|i| match i % 3 {
                0 => None,
                _ => Some(long.as_str()),
            })
            .collect();
        let mut b = BatchBuilder::new(0.0, values.len());
        b.typed_dict("g", "series", &values);
        let (header, data) = b.finish();
        let got = decode_typed(&typed_of(&header), &data).unwrap();
        let TypedColumn::Dict(col) = &got["g"]["series"] else {
            panic!("a dictionary column");
        };
        assert_eq!(col.dict.len(), 1, "one entry, however many rows");
        assert_eq!(col.len(), values.len());
        let (a, b) = (col.get(1).unwrap(), col.get(9_998).unwrap());
        assert!(Arc::ptr_eq(a, b), "equal rows share one allocation");
        let rows: Vec<_> = col.rows().collect();
        assert!(rows[0].is_none(), "a null row stays null");
        assert!(Arc::ptr_eq(rows[2].as_ref().unwrap(), &col.dict[0]));
    }

    #[test]
    fn a_dict_of_many_distinct_strings_round_trips() {
        // 20k distinct strings: the build indexes them in a map, not a scan per row.
        let owned: Vec<String> = (0..20_000).map(|i| format!("v{i}")).collect();
        let values: Vec<Option<&str>> = owned.iter().map(|s| Some(s.as_str())).collect();
        let mut b = BatchBuilder::new(0.0, values.len());
        b.typed_dict("g", "d", &values);
        let (header, data) = b.finish();
        let typed = typed_of(&header);
        assert_eq!(typed["g"]["d"].dict.len(), 20_000);
        let got = decode_typed(&typed, &data).unwrap();
        assert_eq!(
            dict_strings(&got["g"]["d"])[19_999].as_deref(),
            Some("v19999")
        );
    }

    #[test]
    fn dict_dedupes_and_nulls_are_minus_one() {
        let (header, data) = built();
        let typed = typed_of(&header);
        let span = &typed["t"]["d"];
        assert_eq!(span.dict, ["a", "b"]);
        assert_eq!(span.len, 4);
        let codes: Vec<i32> = data[span.byte_offset..span.byte_offset + 16]
            .chunks_exact(4)
            .map(|c| i32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        assert_eq!(codes, [0, -1, 0, 1]);
        assert_eq!(typed["t"]["i"].byte_offset % 4, 0);
        assert!(header.contains(r#""dtype":"dict""#));
    }

    #[test]
    fn typed_span_out_of_buffer_is_refused() {
        let (header, data) = built();
        let typed = typed_of(&header);
        let err = decode_typed(&typed, &data[..data.len() - 8]).unwrap_err();
        assert!(matches!(err, WireError::TypedOutOfBuffer { .. }), "{err}");
    }

    #[test]
    fn misaligned_i32_offset_is_refused() {
        let (header, data) = built();
        let mut typed = typed_of(&header);
        typed
            .get_mut("t")
            .unwrap()
            .get_mut("i")
            .unwrap()
            .byte_offset += 1;
        let err = decode_typed(&typed, &data).unwrap_err();
        assert!(matches!(err, WireError::Misaligned { .. }), "{err}");
    }

    #[test]
    fn code_past_dict_is_refused() {
        let (header, mut data) = built();
        let typed = typed_of(&header);
        let at = typed["t"]["d"].byte_offset;
        data[at..at + 4].copy_from_slice(&2i32.to_le_bytes());
        let err = decode_typed(&typed, &data).unwrap_err();
        assert!(matches!(err, WireError::CodeOutOfDict { .. }), "{err}");
        data[at..at + 4].copy_from_slice(&(-2i32).to_le_bytes());
        assert!(decode_typed(&typed, &data).is_err());
    }

    #[test]
    fn name_in_both_sections_is_refused() {
        let mut b = BatchBuilder::new(0.0, 1);
        b.column("g", "x", &[1.0]).typed_i32("g", "x", &[1]);
        let (header, data) = b.finish_unchecked();
        assert!(decode_batch(&header, &data).unwrap_err().contains("both"));
        let header = r#"{"columns":{"g":{"x":[0,1]}},"typed":{"g":{"x":{"dtype":"u8","byte_offset":8,"len":1}}}}"#;
        assert!(
            decode_columns(header, &[0; 12])
                .unwrap_err()
                .contains("both")
        );
    }

    #[test]
    fn typed_columns_decode_beside_f64() {
        let (header, data) = built();
        let (_, cols) = decode_batch(&header, &data).unwrap();
        assert_eq!(cols.get("state", "s"), Some(&[1.0, 2.0, 3.0][..]));
        let got = decode_typed(&typed_of(&header), &data).unwrap();
        assert_eq!(got["t"]["u"], TypedColumn::U8(vec![7, 8, 9]));
        assert_eq!(
            dict_strings(&got["t"]["d"]),
            [Some("a".into()), None, Some("a".into()), Some("b".into())]
        );
        let mut a = AnswerBuilder::new();
        a.typed_u8("g", "f", &[1]);
        let (h, d) = a.finish();
        assert!(decode_columns(&h, &d).is_ok());
    }

    proptest! {
        #[test]
        fn typed_round_trips(
            n in 0usize..20,
            f in proptest::collection::vec(any::<f64>(), 0..10),
            seed in any::<u64>(),
        ) {
            let mut r = seed;
            let mut next = move || { r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (r >> 33) as u32 };
            let i: Vec<i32> = (0..n).map(|_| next() as i32).collect();
            let u: Vec<u8> = (0..n).map(|_| next() as u8).collect();
            let d: Vec<Option<String>> = (0..n).map(|_| { let k = next() % 4; (k != 3).then(|| format!("v{k}")) }).collect();
            let dr: Vec<Option<&str>> = d.iter().map(|o| o.as_deref()).collect();
            let mut b = BatchBuilder::new(0.0, n);
            b.column("g", "f", &f).typed_i32("t", "i", &i).typed_u8("t", "u", &u).typed_dict("t", "d", &dr);
            let (header, data) = b.finish();
            let (_, cols) = decode_batch(&header, &data).unwrap();
            let same = cols.get("g", "f").unwrap().iter().zip(&f).all(|(a, b)| a.to_bits() == b.to_bits());
            prop_assert!(same);
            let got = decode_typed(&typed_of(&header), &data).unwrap();
            prop_assert_eq!(&got["t"]["i"], &TypedColumn::I32(i));
            prop_assert_eq!(&got["t"]["u"], &TypedColumn::U8(u));
            prop_assert_eq!(dict_strings(&got["t"]["d"]), d);
        }
    }
}
