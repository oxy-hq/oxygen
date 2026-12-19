//! `state_values` reads. Each first takes the newest version of every (series, t, feature) by
//! `written_at`, then `run_id` (design §10.2), and only then filters on `available_at`: a
//! filter on a key column may run before the pick, one on a value column may not.

use super::cells::{Row, parse_all};
use super::sql::{Keyed, Scope, between, in_list, txt, us};
use crate::store::sql::str_lit;
use oxy_airdynamic::batch::{FeatureId, SeriesKey, StateBatch};
use oxy_airdynamic::ports::PortError;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The newest version of each state key `key_filter` keeps; `key_filter` names key columns
/// only (`series_key`, `t`, `feature`).
fn newest(scope: &Scope<'_>, key_filter: &str) -> String {
    Keyed {
        table: "state_values",
        key: "series_key, t, feature",
        filter: format!("{} AND ({key_filter})", scope.visible()),
    }
    .ranked("written_at DESC, run_id DESC")
}

/// `rows` (a state subquery, every column) cast to text, filtered by `filter`, in key order.
fn project(rows: &str, filter: &str) -> String {
    format!(
        "SELECT {}, {}, {}, {}, {} FROM {rows} AS s WHERE {filter} \
         ORDER BY series_key, t, feature",
        txt("series_key"),
        txt("t"),
        txt("feature"),
        txt("value"),
        us("available_at"),
    )
}

/// Every key with `t ∈ [from, to]`, whatever its `available_at`.
pub(in crate::store) fn window(scope: &Scope<'_>, from: i64, to: i64) -> String {
    project(&newest(scope, &between("t", from, to)), "TRUE")
}

/// Every key of `series` whose newest version became available in `[from_us, to_us]`.
pub(in crate::store) fn available_in(
    scope: &Scope<'_>,
    series: &[&str],
    from_us: i64,
    to_us: i64,
) -> String {
    let keys = in_list("series_key", series.iter().copied());
    project(
        &newest(scope, &keys),
        &between("epoch_us(available_at)", from_us, to_us),
    )
}

/// Per (series, as-of instant) pair and feature (all, or those listed): of the newest values
/// available at or before the instant, the one with the latest `t`. One row per key, however
/// many pairs pick it.
pub(in crate::store) fn as_of(
    scope: &Scope<'_>,
    pairs: &[(&str, i64)],
    features: Option<&[FeatureId]>,
) -> String {
    let values: Vec<String> = pairs
        .iter()
        .map(|(s, at)| format!("({}, CAST({at} AS BIGINT))", str_lit(s)))
        .collect();
    let mut keys = "series_key IN (SELECT q_series FROM q)".to_string();
    if let Some(f) = features {
        keys = format!("{keys} AND {}", in_list("feature", f.iter().map(|f| &*f.0)));
    }
    let picks = format!(
        "(SELECT n.*, row_number() OVER (PARTITION BY q.q_series, q.q_as_of, n.feature \
         ORDER BY n.t DESC) AS pick_ FROM {newest} AS n JOIN q ON n.series_key = q.q_series \
         AND epoch_us(n.available_at) <= q.q_as_of)",
        newest = newest(scope, &keys),
    );
    let picked = format!(
        "(SELECT DISTINCT series_key, t, feature, value, available_at FROM {picks} AS c \
         WHERE pick_ = 1)"
    );
    format!(
        "WITH q (q_series, q_as_of) AS (VALUES {}) {}",
        values.join(", "),
        project(&picked, "TRUE")
    )
}

/// State rows by key: what several reads return, merged.
#[derive(Default)]
pub(in crate::store) struct StateRows(BTreeMap<(Arc<str>, i64, Arc<str>), (f64, i64)>);

impl StateRows {
    /// Adds the rows of a [`project`]ed read.
    pub fn add(&mut self, rows: &[Vec<Option<String>>]) -> Result<(), PortError> {
        let parsed = parse_all("state_values", rows, |r: &Row<'_>| {
            let key = (Arc::from(r.text(0)?), r.num(1)?, Arc::from(r.text(2)?));
            Ok((key, (r.num(3)?, r.num(4)?)))
        })?;
        self.0.extend(parsed);
        Ok(())
    }

    /// The rows, one per key, in key order.
    pub fn batch(self) -> StateBatch {
        let mut out = StateBatch::default();
        for ((series, t, feature), (value, available_at)) in self.0 {
            out.series.push(SeriesKey(series));
            out.t.push(t);
            out.feature.push(FeatureId(feature));
            out.value.push(value);
            out.available_at.push(available_at);
        }
        out
    }
}
