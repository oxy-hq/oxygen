//! Stage rows to a world call's frames, and a world answer back to the engine's rows.
//!
//! A frame (design §9.2) is one column group of the batch: the entity as the dictionary
//! column `series`, the grain step `t` as `i32`, and one column per measure. The answer is one
//! frame under the group `out`, its `length` in the header. Everything a module answers is
//! untrusted: each decoder checks every column's length and type, and maps every name back
//! against the world before the engine sees it.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use oxy_airdynamic::batch::{EventBatch, EventId, SeriesKey, TargetId};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::module::ObservedRows;
use oxy_airdynamic::ports::semantic::{Column, StageRows};
use oxy_airdynamic_wire::codes::CensorKind;
use oxy_airdynamic_wire::world::WorldDef;
use oxy_decision_wire::typed::{DictColumn, TypedColumn, TypedMap, decode_typed};
use oxy_decision_wire::wire::{BatchBuilder, ColumnMap, decode_columns};
use serde::Deserialize;

/// A frame's entity column.
pub const SERIES: &str = "series";
/// A frame's grain-step column.
pub const T: &str = "t";
/// The group a world answer's columns are under.
const OUT: &str = "out";

fn refused(why: String) -> PortError {
    PortError::Refused(why)
}

/// `rows` as the frame `group` of `b`: `entity` → the dictionary column `series`, `t` → `i32`
/// (a step outside `i32` is refused here, before V8), `F64` → `f64` (null → NaN), `I64` →
/// `i32` when every value is present and fits, else `f64`, `Str` → a dictionary.
pub fn encode_stage(rows: &StageRows, group: &str, b: &mut BatchBuilder) -> Result<(), PortError> {
    let n = rows.t.len();
    check_stage(rows, group)?;
    let t = (rows.t.iter().enumerate())
        .map(|(i, &t)| i32::try_from(t).map_err(|_| refused(format!("t outside i32 at row {i}"))))
        .collect::<Result<Vec<i32>, _>>()?;
    let series: Vec<Option<&str>> = rows.entity.iter().map(|e| Some(&**e)).collect();
    b.typed_dict(group, SERIES, &series).typed_i32(group, T, &t);
    for (name, column) in &rows.columns {
        encode_column(b, group, name, column);
    }
    debug_assert_eq!(series.len(), n);
    Ok(())
}

/// Every column as long as `t`, and none named as a frame's own column.
fn check_stage(rows: &StageRows, group: &str) -> Result<(), PortError> {
    let n = rows.t.len();
    let lens = std::iter::once((SERIES, rows.entity.len()))
        .chain(rows.columns.iter().map(|(k, c)| (k.as_str(), c.len())));
    for (name, len) in lens {
        if len != n {
            return Err(refused(format!(
                "{group}.{name} has {len} values; the frame has {n} rows"
            )));
        }
    }
    let reserved = [SERIES, T, "length"];
    match rows.columns.keys().find(|k| reserved.contains(&k.as_str())) {
        Some(k) => Err(refused(format!(
            "{group}: a measure named `{k}` collides with the frame's own column"
        ))),
        None => Ok(()),
    }
}

fn encode_column(b: &mut BatchBuilder, group: &str, name: &str, column: &Column) {
    match column {
        Column::F64(v) => {
            let v: Vec<f64> = v.iter().map(|x| x.unwrap_or(f64::NAN)).collect();
            b.column(group, name, &v);
        }
        Column::I64(v) => match (v.iter())
            .map(|x| x.and_then(|x| i32::try_from(x).ok()))
            .collect::<Option<Vec<i32>>>()
        {
            Some(ints) => {
                b.typed_i32(group, name, &ints);
            }
            None => {
                let v: Vec<f64> = v.iter().map(|x| x.map_or(f64::NAN, |x| x as f64)).collect();
                b.column(group, name, &v);
            }
        },
        Column::Str(v) => {
            let v: Vec<Option<&str>> = v.iter().map(|x| x.as_deref()).collect();
            b.typed_dict(group, name, &v);
        }
    }
}

/// One column of a world answer.
#[derive(Debug, Clone, PartialEq)]
pub enum FrameColumn {
    F64(Vec<f64>),
    I32(Vec<i32>),
    U8(Vec<u8>),
    /// Codes into a dictionary of shared strings: a repeated string is held once.
    Dict(DictColumn),
}

impl FrameColumn {
    fn len(&self) -> usize {
        match self {
            FrameColumn::F64(v) => v.len(),
            FrameColumn::I32(v) => v.len(),
            FrameColumn::U8(v) => v.len(),
            FrameColumn::Dict(v) => v.len(),
        }
    }

    fn type_name(&self) -> &'static str {
        match self {
            FrameColumn::F64(_) => "a Float64Array",
            FrameColumn::I32(_) => "an Int32Array",
            FrameColumn::U8(_) => "a Uint8Array",
            FrameColumn::Dict(_) => "a string[]",
        }
    }
}

/// A world answer: `length` rows, every column exactly that long.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub export: &'static str,
    pub length: usize,
    pub columns: BTreeMap<String, FrameColumn>,
}

#[derive(Deserialize)]
struct AnswerHead {
    length: usize,
    #[serde(default)]
    columns: ColumnMap,
    #[serde(default)]
    typed: TypedMap,
}

/// `export`'s answer, as the isolate packed it, read into a [`Frame`].
pub fn read_answer(export: &'static str, header: &str, data: &[u8]) -> Result<Frame, PortError> {
    let bad = |why: String| refused(format!("{export}: {why}"));
    let head: AnswerHead =
        serde_json::from_str(header).map_err(|e| bad(format!("the answer header: {e}")))?;
    if let Some(g) = (head.columns.keys().chain(head.typed.keys())).find(|g| *g != OUT) {
        return Err(bad(format!("the answer has a column group `{g}`")));
    }
    let f64s = decode_columns(header, data).map_err(bad)?;
    let typed = decode_typed(&head.typed, data).map_err(|e| bad(e.to_string()))?;
    let mut columns = BTreeMap::new();
    // Every group is `out` (checked above).
    for (name, v) in f64s.into_groups().into_values().flatten() {
        columns.insert(name, FrameColumn::F64(v));
    }
    for (name, c) in typed.into_values().flatten() {
        let c = match c {
            TypedColumn::I32(v) => FrameColumn::I32(v),
            TypedColumn::U8(v) => FrameColumn::U8(v),
            TypedColumn::Dict(v) => FrameColumn::Dict(v),
        };
        columns.insert(name, c);
    }
    let frame = Frame {
        export,
        length: head.length,
        columns,
    };
    frame.check_lengths()?;
    Ok(frame)
}

impl Frame {
    fn refused(&self, why: String) -> PortError {
        refused(format!("{}: {why}", self.export))
    }

    /// Every column exactly `length` values.
    pub fn check_lengths(&self) -> Result<(), PortError> {
        match self.columns.iter().find(|(_, c)| c.len() != self.length) {
            Some((name, c)) => Err(self.refused(format!(
                "{name} has {} values; the frame's length is {}",
                c.len(),
                self.length
            ))),
            None => Ok(()),
        }
    }

    fn column(&self, name: &str) -> Result<&FrameColumn, PortError> {
        self.columns
            .get(name)
            .ok_or_else(|| self.refused(format!("the answer has no `{name}` column")))
    }

    fn wrong(&self, name: &str, c: &FrameColumn, want: &str) -> PortError {
        self.refused(format!("`{name}` is {}, not {want}", c.type_name()))
    }

    fn f64s(&self, name: &str) -> Result<&[f64], PortError> {
        match self.column(name)? {
            FrameColumn::F64(v) => Ok(v),
            c => Err(self.wrong(name, c, "a Float64Array")),
        }
    }

    fn steps(&self, name: &str) -> Result<Vec<i64>, PortError> {
        match self.column(name)? {
            FrameColumn::I32(v) => Ok(v.iter().map(|&t| i64::from(t)).collect()),
            c => Err(self.wrong(name, c, "an Int32Array")),
        }
    }

    fn u8s(&self, name: &str) -> Result<&[u8], PortError> {
        match self.column(name)? {
            FrameColumn::U8(v) => Ok(v),
            c => Err(self.wrong(name, c, "a Uint8Array")),
        }
    }

    /// A string column with no null: its codes, each an index into its dictionary.
    fn strings(&self, name: &str) -> Result<&DictColumn, PortError> {
        let v = match self.column(name)? {
            FrameColumn::Dict(v) => v,
            c => return Err(self.wrong(name, c, "a string[]")),
        };
        match v.codes.iter().position(|&c| c < 0) {
            Some(i) => Err(self.refused(format!("{name} is null at row {i}"))),
            None => Ok(v),
        }
    }

    /// A string column with no null, one shared `Arc` per row (no per-row copy).
    fn arcs(&self, name: &str) -> Result<Vec<Arc<str>>, PortError> {
        let v = self.strings(name)?;
        Ok(v.codes
            .iter()
            .map(|&c| Arc::clone(&v.dict[c as usize]))
            .collect())
    }

    /// Each dictionary entry of `name` resolved once; a row whose entry `find` misses is
    /// refused as `unknown {what}` at its row. The entry itself is module text (it may hold an
    /// entity key), so it goes to the log, never into the error (module doc).
    fn resolve<T: Clone>(
        &self,
        name: &str,
        what: &str,
        find: impl Fn(&str) -> Option<T>,
    ) -> Result<(&DictColumn, Vec<T>), PortError> {
        let v = self.strings(name)?;
        let found: Vec<Option<T>> = v.dict.iter().map(|s| find(s)).collect();
        let out = (v.codes.iter().enumerate())
            .map(|(i, &c)| {
                found[c as usize].clone().ok_or_else(|| {
                    let entry = super::capped(v.dict[c as usize].to_string());
                    tracing::warn!(export = self.export, entry = %entry, "airdynamic module: unknown {what}");
                    self.refused(format!("unknown {what} at row {i}"))
                })
            })
            .collect::<Result<_, _>>()?;
        Ok((v, out))
    }
}

/// `observe`'s answer: `series`, `target` (a target the world declares), `t`, `lo`, `hi` and
/// `kind` (a censor code, 0–6).
pub fn decode_observed(f: &Frame, def: &WorldDef) -> Result<ObservedRows, PortError> {
    let find = |name: &str| {
        let t = def.targets.iter().find(|t| t.name == name)?;
        Some(TargetId::from(t.name.as_str()))
    };
    let (_, target) = f.resolve("target", "target", find)?;
    let kind = (f.u8s("kind")?.iter().enumerate())
        .map(|(i, &k)| {
            CensorKind::try_from(k)
                .map_err(|_| f.refused(format!("kind {k} at row {i} is not a censor kind (0-6)")))
        })
        .collect::<Result<_, _>>()?;
    Ok(ObservedRows {
        entity: f.arcs(SERIES)?,
        target,
        t: f.steps(T)?,
        lo: f.f64s("lo")?.to_vec(),
        hi: f.f64s("hi")?.to_vec(),
        kind,
    })
}

/// `events`' answer: `event` (an event the world declares), `series` (the entity, keyed on the
/// event's target), `t`, `threshold`, `lostLo` and `lostHi`.
pub fn decode_events(f: &Frame, def: &WorldDef) -> Result<EventBatch, PortError> {
    let find = |name: &str| def.events.iter().position(|e| e.name == name);
    let (event_col, events) = f.resolve("event", "event", find)?;
    let entities = f.strings(SERIES)?;
    let ids: Vec<EventId> = (def.events.iter())
        .map(|e| EventId::from(e.name.as_str()))
        .collect();
    // One key per distinct (event, entity): a key is built once, then shared by its rows.
    let mut keys: HashMap<(i32, i32), SeriesKey> = HashMap::new();
    let mut out = EventBatch::default();
    for ((&ev, &code), &entity) in events.iter().zip(&event_col.codes).zip(&entities.codes) {
        out.event.push(ids[ev].clone());
        let key = keys.entry((code, entity)).or_insert_with(|| {
            let e = &def.events[ev];
            SeriesKey::new(&def.name, &e.target, &entities.dict[entity as usize])
        });
        out.series.push(key.clone());
    }
    out.t = f.steps(T)?;
    out.threshold = f.f64s("threshold")?.to_vec();
    out.lost_lo = f.f64s("lostLo")?.to_vec();
    out.lost_hi = f.f64s("lostHi")?.to_vec();
    Ok(out)
}

/// `derive`'s answer, a frame like its input: `series`, `t` and one column per measure
/// (`f64` → `F64`, `i32`/`u8` → `I64`, strings → `Str`).
pub fn decode_stage(f: &Frame) -> Result<StageRows, PortError> {
    let entity = f.arcs(SERIES)?;
    let t = f.steps(T)?;
    let columns = (f.columns.iter())
        .filter(|(k, _)| k.as_str() != SERIES && k.as_str() != T)
        .map(|(k, c)| (k.clone(), stage_column(c)))
        .collect();
    Ok(StageRows { entity, t, columns })
}

fn stage_column(c: &FrameColumn) -> Column {
    match c {
        FrameColumn::F64(v) => Column::F64(v.iter().map(|&x| (!x.is_nan()).then_some(x)).collect()),
        FrameColumn::I32(v) => Column::I64(v.iter().map(|&x| Some(i64::from(x))).collect()),
        FrameColumn::U8(v) => Column::I64(v.iter().map(|&x| Some(i64::from(x))).collect()),
        FrameColumn::Dict(v) => Column::Str(v.rows().collect()),
    }
}

#[cfg(test)]
#[path = "frames_tests.rs"]
mod tests;
