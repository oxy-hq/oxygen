//! The optional cost figures and progress of a statement, read leniently.
//!
//! Every figure is **absent when the engine did not report it**: an engine built
//! before the figures existed sends none, a statement that failed before it was
//! planned has none, and a cache hit sends zeros it means. Absent is never read as
//! `0`, because "read nothing" and "not measured" are different findings.
//!
//! A figure of the wrong type (a string for a count, a negative byte total, a
//! percentage of 140) is dropped on its own and reads as absent: one bad field must
//! not take the row, and with it the page's other rows, down. The rest of the row is
//! as strict as it was.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// The largest whole number a JSON double carries exactly.
const MAX_EXACT: f64 = 9_007_199_254_740_992.0;

/// A count: a non-negative whole JSON number. Anything else is absent.
pub fn count_of(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64().or_else(|| {
            let f = n.as_f64()?;
            (f.is_finite() && (0.0..=MAX_EXACT).contains(&f) && f.fract() == 0.0)
                .then_some(f as u64)
        }),
        _ => None,
    }
}

/// A measure: a finite, non-negative JSON number. Anything else is absent.
pub fn measure_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite() && *f >= 0.0),
        _ => None,
    }
}

/// A percentage: a finite number from 0 to 100. Anything else is absent.
pub fn percent_of(v: &Value) -> Option<f64> {
    measure_of(v).filter(|f| *f <= 100.0)
}

fn lenient<'de, D, T>(d: D, read: fn(&Value) -> Option<T>) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<Value>::deserialize(d)?.as_ref().and_then(read))
}

pub fn lenient_count<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    lenient(d, count_of)
}

pub fn lenient_measure<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    lenient(d, measure_of)
}

pub fn lenient_percent<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    lenient(d, percent_of)
}

pub fn lenient_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    lenient(d, |v| v.as_bool())
}

fn is_none<T>(v: &Option<T>) -> bool {
    v.is_none()
}

/// What a finished statement cost, as the engine reported it. Each field is
/// present only when known, here and on the wire to the console.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CostFigures {
    /// Bytes read from storage (object store, local files, the catalog).
    #[serde(deserialize_with = "lenient_count", skip_serializing_if = "is_none")]
    pub bytes_read: Option<u64>,
    /// Read operations: object-store GETs.
    #[serde(deserialize_with = "lenient_count", skip_serializing_if = "is_none")]
    pub read_requests: Option<u64>,
    #[serde(deserialize_with = "lenient_count", skip_serializing_if = "is_none")]
    pub bytes_written: Option<u64>,
    #[serde(deserialize_with = "lenient_count", skip_serializing_if = "is_none")]
    pub rows_scanned: Option<u64>,
    /// CPU time summed over the engine's threads.
    #[serde(deserialize_with = "lenient_measure", skip_serializing_if = "is_none")]
    pub cpu_seconds: Option<f64>,
    #[serde(deserialize_with = "lenient_count", skip_serializing_if = "is_none")]
    pub peak_memory_bytes: Option<u64>,
    /// Peak size of the temp directory: what spilled to disk.
    #[serde(deserialize_with = "lenient_count", skip_serializing_if = "is_none")]
    pub peak_temp_bytes: Option<u64>,
    /// `true` only when the result cache answered. Absent when the statement ran.
    #[serde(deserialize_with = "lenient_flag", skip_serializing_if = "is_none")]
    pub from_cache: Option<bool>,
}

#[cfg(test)]
mod tests;
