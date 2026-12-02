//! The columnar wire between the decision engine and a decision module
//! (ruling R-a3), written once: the engine packs batches and reads answers
//! with it (`oxy-app`'s `decision::codec`), and the isolate checks and
//! unpacks them with it (`oxy-api-custom-apps`'s `decision::transport`).
//!
//! One packed little-endian `f64` buffer plus a JSON header naming each
//! column's `[offset, len]`, both ways. Offsets and lengths count **`f64`
//! elements**, not bytes; the module sees each column as a `Float64Array`
//! view (`subarray`) over one buffer.
//!
//! ```text
//! into the module   {"t":3,"shape":{"rows":4,…},"columns":{"state":{"s":[0,4]},"history":{"sales":[4,28]}}}
//! out of the module {"columns":{"action":{"x":[0,4]}}}
//! ```
//!
//! What a column may hold, and how many values, is the isolate's to check
//! (`transport::check_batch` / `check_answer`), not this module's.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

// `Float64Array` reads the platform's byte order; the buffer is written
// little-endian. Every target this ships on is little-endian, and this makes
// a port that is not fail to build instead of silently reading garbage.
#[cfg(target_endian = "big")]
compile_error!("the decision wire assumes a little-endian target");

/// `group → field → [offset, len]`, in `f64` elements.
pub type ColumnMap = BTreeMap<String, BTreeMap<String, [usize; 2]>>;

/// What a batched call hands the module.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchHeader {
    /// The simulation step this batch is at.
    pub t: f64,
    pub shape: BatchShape,
    /// Who the rows are. The isolate seeds each row's `batch.random(row)` from them; the
    /// module does not see them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<RowKeys>,
    pub columns: ColumnMap,
}

/// Row `(c · S + s) · E + e` is entity `entities[e]` in scenario `scenarios[s]`, for every
/// candidate `c`: the engine's own keys (entity key, scenario id), never indices, so a row
/// is named the same whatever batch it lands in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowKeys {
    pub entities: Vec<String>,
    pub scenarios: Vec<u32>,
}

/// The batch's dimensions. `rows` is the one the transport reads; the rest
/// (entities, scenarios, candidates, …) passes through to the module as is.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchShape {
    pub rows: usize,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// What a module's answer carries beside its buffer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnswerHeader {
    pub columns: ColumnMap,
}

/// Columns being packed into one buffer, and the header naming them.
#[derive(Debug, Default)]
struct Packer {
    columns: ColumnMap,
    data: Vec<u8>,
}

impl Packer {
    fn group(&mut self, group: &str) {
        self.columns.entry(group.to_string()).or_default();
    }

    fn column(&mut self, group: &str, field: &str, values: &[f64]) {
        let offset = self.data.len() / 8;
        self.data.reserve(values.len() * 8);
        for v in values {
            self.data.extend_from_slice(&v.to_le_bytes());
        }
        (self.columns.entry(group.to_string()).or_default())
            .insert(field.to_string(), [offset, values.len()]);
    }
}

/// Builds one batch: the header and the packed buffer together.
pub struct BatchBuilder {
    t: f64,
    shape: BatchShape,
    keys: Option<RowKeys>,
    packer: Packer,
}

impl BatchBuilder {
    pub fn new(t: f64, rows: usize) -> Self {
        Self {
            t,
            shape: BatchShape {
                rows,
                extra: serde_json::Map::new(),
            },
            keys: None,
            packer: Packer::default(),
        }
    }

    /// Add a dimension the module reads from `shape` beside `rows`.
    pub fn shape(&mut self, key: &str, value: serde_json::Value) -> &mut Self {
        self.shape.extra.insert(key.to_string(), value);
        self
    }

    /// Name the rows ([`RowKeys`]).
    pub fn keys(&mut self, entities: &[String], scenarios: &[u32]) -> &mut Self {
        self.keys = Some(RowKeys {
            entities: entities.to_vec(),
            scenarios: scenarios.to_vec(),
        });
        self
    }

    /// An empty group, so the module finds it even with no columns.
    pub fn group(&mut self, group: &str) -> &mut Self {
        self.packer.group(group);
        self
    }

    /// Append `values` as `group.field`. A later column of the same name
    /// replaces the earlier one in the header.
    pub fn column(&mut self, group: &str, field: &str, values: &[f64]) -> &mut Self {
        self.packer.column(group, field, values);
        self
    }

    pub fn finish(self) -> (String, Vec<u8>) {
        let header = BatchHeader {
            t: self.t,
            shape: self.shape,
            keys: self.keys,
            columns: self.packer.columns,
        };
        let header = serde_json::to_string(&header).expect("a batch header serializes");
        (header, self.packer.data)
    }
}

/// Builds one answer, as a module packs it (for a module written in Rust).
#[derive(Default)]
pub struct AnswerBuilder {
    packer: Packer,
}

impl AnswerBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn column(&mut self, group: &str, field: &str, values: &[f64]) -> &mut Self {
        self.packer.column(group, field, values);
        self
    }

    pub fn finish(self) -> (String, Vec<u8>) {
        let header = AnswerHeader {
            columns: self.packer.columns,
        };
        let header = serde_json::to_string(&header).expect("an answer header serializes");
        (header, self.packer.data)
    }
}

/// Decoded columns, by group then field.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Columns(BTreeMap<String, BTreeMap<String, Vec<f64>>>);

impl Columns {
    pub fn get(&self, group: &str, field: &str) -> Option<&[f64]> {
        self.0.get(group)?.get(field).map(Vec::as_slice)
    }

    pub fn groups(&self) -> &BTreeMap<String, BTreeMap<String, Vec<f64>>> {
        &self.0
    }

    pub fn into_groups(self) -> BTreeMap<String, BTreeMap<String, Vec<f64>>> {
        self.0
    }
}

/// Every column `columns` names, read out of `data`.
fn read_columns(columns: ColumnMap, data: &[u8], what: &str) -> Result<Columns, String> {
    let values = f64_values(data)?;
    let mut out = BTreeMap::new();
    for (group, fields) in columns {
        let mut decoded = BTreeMap::new();
        for (field, [offset, len]) in fields {
            let slice = span(&values, offset, len)
                .ok_or_else(|| format!("{group}.{field} lies outside the {what}'s buffer"))?;
            decoded.insert(field, slice.to_vec());
        }
        out.insert(group, decoded);
    }
    Ok(Columns(out))
}

/// Decode an answer (`{"columns": …}` and its buffer).
pub fn decode_columns(header: &str, data: &[u8]) -> Result<Columns, String> {
    let header: AnswerHeader =
        serde_json::from_str(header).map_err(|e| format!("the answer header is not valid: {e}"))?;
    read_columns(header.columns, data, "answer")
}

/// Decode a batch: its header, and its columns as the module sees them.
pub fn decode_batch(header: &str, data: &[u8]) -> Result<(BatchHeader, Columns), String> {
    let header: BatchHeader =
        serde_json::from_str(header).map_err(|e| format!("the batch header is not valid: {e}"))?;
    let columns = read_columns(header.columns.clone(), data, "batch")?;
    Ok((header, columns))
}

/// How many `f64`s `data` holds; an error when it is not a whole number.
pub fn whole_f64s(data: &[u8]) -> Result<usize, String> {
    if data.len() % 8 != 0 {
        return Err(format!(
            "a buffer of {} bytes is not a whole number of f64 values",
            data.len()
        ));
    }
    Ok(data.len() / 8)
}

/// `data` read as little-endian `f64`s.
pub fn f64_values(data: &[u8]) -> Result<Vec<f64>, String> {
    whole_f64s(data)?;
    Ok(data
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().expect("an 8-byte chunk")))
        .collect())
}

/// `values[offset..offset + len]`, when it lies inside.
pub fn span(values: &[f64], offset: usize, len: usize) -> Option<&[f64]> {
    values.get(offset..offset.checked_add(len)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_wire_batch_and_answer_round_trip() {
        let mut b = BatchBuilder::new(2.0, 2);
        b.shape("entities", serde_json::json!(2))
            .group("action")
            .column("state", "s", &[1.0, -0.0])
            .column("history", "sales", &[1.0, 2.0, 3.0, 4.0]);
        let (header, data) = b.finish();
        let (parsed, columns) = decode_batch(&header, &data).unwrap();
        assert_eq!((parsed.t, parsed.shape.rows), (2.0, 2));
        assert_eq!(parsed.keys, None, "no keys named, none sent");
        assert!(!header.contains("keys"));
        assert_eq!(parsed.shape.extra["entities"], 2);
        assert_eq!(parsed.columns["history"]["sales"], [2, 4]);
        assert!(columns.groups()["action"].is_empty());
        assert_eq!(
            columns.get("state", "s").unwrap()[1].to_bits(),
            (-0.0f64).to_bits()
        );

        let mut a = AnswerBuilder::new();
        a.column("action", "x", &[f64::INFINITY, 5.0]);
        let (header, data) = a.finish();
        let decoded = decode_columns(&header, &data).unwrap();
        assert_eq!(decoded.get("action", "x"), Some(&[f64::INFINITY, 5.0][..]));
        assert!(
            decode_columns(&header, &data[..8])
                .unwrap_err()
                .contains("outside")
        );
        assert!(
            decode_columns(&header, &data[..7])
                .unwrap_err()
                .contains("whole number")
        );
    }

    #[test]
    fn decision_wire_batch_carries_its_row_keys() {
        let mut b = BatchBuilder::new(0.0, 4);
        b.keys(&["s1".into(), "s/2".into()], &[3, 7]);
        let (header, data) = b.finish();
        let (parsed, _) = decode_batch(&header, &data).unwrap();
        assert_eq!(
            parsed.keys,
            Some(RowKeys {
                entities: vec!["s1".into(), "s/2".into()],
                scenarios: vec![3, 7],
            })
        );
    }
}
