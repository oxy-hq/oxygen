//! The read path: every [`AirhouseStore`](oxy_airdynamic::ports::store::AirhouseStore) read
//! but `committed` (in `read_committed`), and the pieces `committed` shares.
//!
//! Each read runs `ensure` first (a store read errors on a missing table), then one or more
//! `SELECT`s, none mutating. A long key list is read in chunks of [`CHUNK_ROWS`], so no
//! statement grows with the caller's input.

mod cells;
mod predictions;
mod sql;
mod state;
mod support;

pub(crate) use cells::{Row, parse_all};
pub(crate) use sql::{Keyed, SCORE_WINNER, Scope, in_list, txt, us};
pub(super) use state::StateRows;

use super::{AirhouseSql, CHUNK_ROWS};
use crate::store::sql::str_lit;
use oxy_airdynamic::batch::{DecisionBatch, FeatureId, PredictionBatch, SeriesKey, StateBatch};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::{DecisionKey, StateQuery, SupportBins};
use oxy_airdynamic_wire::codes::PredictionSource;
use std::collections::BTreeSet;
use std::sync::Arc;
use uuid::Uuid;

type Rows = Vec<Vec<Option<String>>>;

/// One workspace's reads.
pub(super) struct Reader<'a> {
    pub sql: &'a dyn AirhouseSql,
    pub ws: Uuid,
}

impl Reader<'_> {
    /// Runs the workspace's DDL, so a read of an empty world sees empty tables.
    pub async fn ensure(&self) -> Result<(), PortError> {
        Ok(self.sql.ensure(self.ws).await?)
    }

    pub async fn rows(&self, sql: &str) -> Result<Rows, PortError> {
        Ok(self.sql.query(self.ws, sql).await?)
    }

    /// `make` over `items` in chunks of [`CHUNK_ROWS`], the rows concatenated in chunk order.
    async fn chunked<T>(
        &self,
        items: &[T],
        make: impl Fn(&[T]) -> String,
    ) -> Result<Rows, PortError> {
        let mut out = Vec::new();
        for chunk in items.chunks(CHUNK_ROWS) {
            out.extend(self.rows(&make(chunk)).await?);
        }
        Ok(out)
    }

    /// The newest version of each prediction `filter` keeps, one batch per level grid.
    pub async fn predictions(
        &self,
        scope: &Scope<'_>,
        filter: &str,
    ) -> Result<Vec<PredictionBatch>, PortError> {
        predictions::parse(&self.rows(&predictions::select(scope, filter)).await?)
    }

    /// [`state::as_of`] over every distinct pair, merged into `out`.
    pub async fn state_as_of(
        &self,
        scope: &Scope<'_>,
        pairs: BTreeSet<(Arc<str>, i64)>,
        features: Option<&[FeatureId]>,
        out: &mut StateRows,
    ) -> Result<(), PortError> {
        let pairs: Vec<(&str, i64)> = pairs.iter().map(|(s, at)| (&**s, *at)).collect();
        let rows = self
            .chunked(&pairs, |c| state::as_of(scope, c, features))
            .await?;
        out.add(&rows)
    }

    /// Every state key with `t ∈ [from, to]`, merged into `out`.
    pub async fn state_window(
        &self,
        scope: &Scope<'_>,
        from: i64,
        to: i64,
        out: &mut StateRows,
    ) -> Result<(), PortError> {
        out.add(&self.rows(&state::window(scope, from, to)).await?)
    }

    /// Every state key of `series` whose newest version became available in `[from, to]`
    /// (UTC micros), merged into `out`.
    pub async fn state_available(
        &self,
        scope: &Scope<'_>,
        series: &[&str],
        (from, to): (i64, i64),
        out: &mut StateRows,
    ) -> Result<(), PortError> {
        let rows = self
            .chunked(series, |c| state::available_in(scope, c, from, to))
            .await?;
        out.add(&rows)
    }

    /// The newest put of each (producer, model version) `filter` keeps.
    pub async fn support(&self, world: &str, filter: &str) -> Result<Vec<SupportBins>, PortError> {
        support::parse(&self.rows(&support::select(world, filter)).await?)
    }

    /// Every committed version of the decisions `filter` keeps, sorted by key, then
    /// `recorded_at`, `written_at` and `run_id`.
    pub async fn decisions(
        &self,
        scope: &Scope<'_>,
        filter: &str,
    ) -> Result<DecisionBatch, PortError> {
        decisions(&self.rows(&decisions_select(scope, filter, "")).await?)
    }
}

/// `table`'s rows of `scope` that `filter` keeps, keyed by `key`.
pub(super) fn keyed<'a>(
    table: &'a str,
    key: &'a str,
    scope: &Scope<'_>,
    filter: &str,
) -> Keyed<'a> {
    Keyed {
        table,
        key,
        filter: format!("{} AND ({filter})", scope.visible()),
    }
}

/// The source name a warehouse pull's predictions carry.
pub(super) fn warehouse() -> String {
    str_lit(PredictionSource::Warehouse.as_str())
}

const DECISION_COLS: &[&str] = &[
    "series_key",
    "t",
    "action",
    "recommended",
    "taken",
    "propensity",
    "arm",
    "policy_version",
    "recorded_at",
    "first_seen",
    "mutated",
];

/// The decision versions `filter` keeps; `with` is a `WITH` clause the filter names, or empty.
fn decisions_select(scope: &Scope<'_>, filter: &str, with: &str) -> String {
    let rows = Keyed {
        table: "decisions",
        key: "series_key, t, action",
        filter: format!("{} AND ({filter})", scope.visible()),
    }
    .deduped();
    let cols: Vec<String> = DECISION_COLS
        .iter()
        .map(|c| match *c {
            "recorded_at" => us(c),
            _ => txt(c),
        })
        .collect();
    format!(
        "{with}SELECT {} FROM {rows} AS d \
         ORDER BY series_key, t, action, recorded_at, written_at, run_id",
        cols.join(", ")
    )
}

fn decisions(rows: &Rows) -> Result<DecisionBatch, PortError> {
    let mut out = DecisionBatch::default();
    let parsed = parse_all("decisions", rows, |r: &Row<'_>| {
        Ok((
            SeriesKey(Arc::from(r.text(0)?)),
            r.num::<i64>(1)?,
            FeatureId(Arc::from(r.text(2)?)),
            (r.opt_num(3)?, r.num(4)?, r.opt_num(5)?),
            (r.opt(6)?.map(Arc::from), Arc::from(r.text(7)?)),
            (r.num(8)?, r.bool(9)?, r.bool(10)?),
        ))
    })?;
    for (series, t, action, (rec, taken, prop), (arm, policy), (at, first, mutated)) in parsed {
        out.series.push(series);
        out.t.push(t);
        out.action.push(action);
        out.recommended.push(rec);
        out.taken.push(taken);
        out.propensity.push(prop);
        out.arm.push(arm);
        out.policy_version.push(policy);
        out.recorded_at.push(at);
        out.first_seen.push(first);
        out.mutated.push(mutated);
    }
    Ok(out)
}

/// `state_at`: one as-of pick per (series, instant) pair and listed feature.
pub(super) async fn state_at(r: &Reader<'_>, q: &StateQuery) -> Result<StateBatch, PortError> {
    if q.series.len() != q.as_of_us.len() {
        return Err(PortError::Refused(
            "series and as_of_us differ in length".into(),
        ));
    }
    if q.series.is_empty() || q.features.is_empty() {
        return Ok(StateBatch::default());
    }
    r.ensure().await?;
    let scope = Scope {
        world: &q.world,
        kind: Some(q.world_kind),
    };
    let pairs = q
        .series
        .iter()
        .map(|s| s.0.clone())
        .zip(q.as_of_us.iter().copied());
    let mut out = StateRows::default();
    r.state_as_of(&scope, pairs.collect(), Some(&q.features), &mut out)
        .await?;
    Ok(out.batch())
}

/// `predictions_by_id`: the newest version of each listed id, across world kinds.
pub(super) async fn predictions_by_id(
    r: &Reader<'_>,
    world: &str,
    ids: &[[u8; 16]],
) -> Result<Vec<PredictionBatch>, PortError> {
    let ids: Vec<String> = ids
        .iter()
        .map(hex::encode)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    r.ensure().await?;
    let scope = Scope { world, kind: None };
    let rows = r
        .chunked(&ids, |c| {
            predictions::select(
                &scope,
                &in_list("prediction_id", c.iter().map(String::as_str)),
            )
        })
        .await?;
    predictions::parse(&rows)
}

/// `decisions_by_key`: every committed version of each listed key.
pub(super) async fn decisions_by_key(
    r: &Reader<'_>,
    scope: &Scope<'_>,
    keys: &[DecisionKey],
) -> Result<DecisionBatch, PortError> {
    let keys: Vec<&DecisionKey> = keys.iter().collect::<BTreeSet<_>>().into_iter().collect();
    if keys.is_empty() {
        return Ok(DecisionBatch::default());
    }
    r.ensure().await?;
    let rows = r
        .chunked(&keys, |c| {
            let values: Vec<String> = c
                .iter()
                .map(|k| {
                    format!(
                        "({}, CAST({} AS BIGINT), {})",
                        str_lit(&k.series.0),
                        k.t,
                        str_lit(&k.action.0)
                    )
                })
                .collect();
            let with = format!(
                "WITH k (k_series, k_t, k_action) AS (VALUES {}) ",
                values.join(", ")
            );
            let filter = "(series_key, t, action) IN (SELECT k_series, k_t, k_action FROM k)";
            decisions_select(scope, filter, &with)
        })
        .await?;
    decisions(&rows)
}

/// `support`: the newest put of each (producer, model version) of the listed producers.
pub(super) async fn support(
    r: &Reader<'_>,
    world: &str,
    producers: &[Arc<str>],
) -> Result<Vec<SupportBins>, PortError> {
    if producers.is_empty() {
        return Ok(vec![]);
    }
    r.ensure().await?;
    let filter = in_list("producer", producers.iter().map(|p| &**p));
    r.support(world, &filter).await
}
