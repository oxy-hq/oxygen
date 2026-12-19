//! `committed`: the step-3 read (design §11.2), field by field as the store port states.
//!
//! Several `SELECT`s, none mutating, each over committed runs only and deduped per design
//! §10.2 (see `reads/sql.rs`). Observations, predictions and scores filter their versions
//! first and then pick the newest; state picks the newest version of each key first and only
//! then filters on `available_at`.

use super::reads::{Reader, Row, Scope, StateRows, keyed, parse_all, warehouse};
use super::sql::{censor_from, str_lit};
use oxy_airdynamic::batch::{ObservationBatch, PredictionBatch, SeriesKey, TargetId};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::{Prior, ReadScope, ScoredVersion};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

type Rows = Vec<Vec<Option<String>>>;

/// A bound written `NULL` is infinite (an infinite bound is the only non-finite one stored):
/// `-inf` for `lo`, `+inf` for `hi`, whatever the row's `censor_kind`.
fn bound(r: &Row<'_>, i: usize, inf: f64) -> Result<f64, PortError> {
    Ok(r.opt_num(i)?.unwrap_or(inf))
}

/// The newest (`DESC`) or earliest (`ASC`) observation per (target, series, t) that `filter`
/// keeps, by `observed_at`, then `written_at`, then `run_id`.
fn obs_select(scope: &Scope<'_>, filter: &str, dir: &str) -> String {
    let order = format!("observed_at {dir}, written_at {dir}, run_id {dir}");
    let rows = keyed("observations", "target, series_key, t", scope, filter).ranked(&order);
    format!(
        "SELECT CAST(series_key AS VARCHAR), CAST(target AS VARCHAR), CAST(t AS VARCHAR), \
         CAST(lo AS VARCHAR), CAST(hi AS VARCHAR), CAST(censor_kind AS VARCHAR), \
         CAST(obs_version AS VARCHAR), CAST(epoch_us(observed_at) AS VARCHAR) \
         FROM {rows} AS o ORDER BY target, series_key, t"
    )
}

fn parse_obs(rows: &Rows) -> Result<ObservationBatch, PortError> {
    let mut out = ObservationBatch::default();
    for cells in rows {
        let r = Row::new("observations", cells);
        out.series.push(SeriesKey(Arc::from(r.text(0)?)));
        out.target.push(TargetId(Arc::from(r.text(1)?)));
        out.t.push(r.num(2)?);
        out.lo.push(bound(&r, 3, f64::NEG_INFINITY)?);
        out.hi.push(bound(&r, 4, f64::INFINITY)?);
        out.kind.push(r.code(5, censor_from)?);
        out.obs_version.push(r.id(6)?);
        out.observed_at.push(r.num(7)?);
    }
    Ok(out)
}

/// Per (target, series), its first committed `t`.
fn first_t_select(scope: &Scope<'_>) -> String {
    format!(
        "SELECT CAST(target AS VARCHAR), CAST(series_key AS VARCHAR), CAST(min(t) AS VARCHAR) \
         FROM oxy_airdynamic.observations WHERE {} GROUP BY target, series_key \
         ORDER BY target, series_key",
        scope.visible()
    )
}

fn parse_first_t(rows: &Rows) -> Result<BTreeMap<(TargetId, SeriesKey), i64>, PortError> {
    let parsed = parse_all("observations", rows, |r: &Row<'_>| {
        let key = (
            TargetId(Arc::from(r.text(0)?)),
            SeriesKey(Arc::from(r.text(1)?)),
        );
        Ok((key, r.num(2)?))
    })?;
    Ok(parsed.into_iter().collect())
}

/// Per prediction, its winning score over rows with `t ∈ [from, to]`: newest by
/// `obs_observed_at`, then `scored_at`, then `run_id`. A retraction stays a winner.
fn scored_select(scope: &Scope<'_>, from: i64, to: i64) -> String {
    let filter = format!("t BETWEEN {from} AND {to}");
    let rows = keyed("scores", "prediction_id", scope, &filter)
        .ranked("obs_observed_at DESC, scored_at DESC, run_id DESC");
    format!(
        "SELECT CAST(prediction_id AS VARCHAR), CAST(obs_version AS VARCHAR), \
         CAST(epoch_us(pred_recorded_at) AS VARCHAR) FROM {rows} AS s ORDER BY prediction_id"
    )
}

fn parse_scored(rows: &Rows) -> Result<BTreeMap<[u8; 16], ScoredVersion>, PortError> {
    let parsed = parse_all("scores", rows, |r: &Row<'_>| {
        let v = ScoredVersion {
            obs_version: r.id(1)?,
            pred_recorded_at: r.num(2)?,
        };
        Ok((r.id(0)?, v))
    })?;
    Ok(parsed.into_iter().collect())
}

/// The window's predictions, plus warehouse pulls issued in the warehouse issue range.
fn predictions_filter(s: &ReadScope) -> String {
    format!(
        "t BETWEEN {} AND {} OR (source = {} AND epoch_us(issued_at) BETWEEN {} AND {})",
        s.window.from,
        s.window.to,
        warehouse(),
        s.warehouse_issued_from_us,
        s.warehouse_issued_to_us,
    )
}

/// State, one row per key, the union of: the values at each returned prediction's
/// `issued_at`; every key with `t` in the window; and every value of the window's series (its
/// observations' and predictions') available over the warehouse issue range.
async fn state(
    r: &Reader<'_>,
    s: &ReadScope,
    scope: &Scope<'_>,
    (obs, predictions): (&ObservationBatch, &[PredictionBatch]),
) -> Result<StateRows, PortError> {
    let mut out = StateRows::default();
    let issued: BTreeSet<(Arc<str>, i64)> = predictions
        .iter()
        .flat_map(|p| p.series.iter().zip(&p.issued_at))
        .map(|(series, at)| (series.0.clone(), *at))
        .collect();
    r.state_as_of(scope, issued, None, &mut out).await?;
    r.state_window(scope, s.window.from, s.window.to, &mut out)
        .await?;
    let series: BTreeSet<&str> = obs
        .series
        .iter()
        .chain(predictions.iter().flat_map(|p| p.series.iter()))
        .map(|k| &*k.0)
        .collect();
    let series: Vec<&str> = series.into_iter().collect();
    let range = (s.warehouse_issued_from_us, s.warehouse_issued_to_us);
    r.state_available(scope, &series, range, &mut out).await?;
    Ok(out)
}

/// The newest version of each observation key with `t ∈ [obs_from, to]`, and the earliest
/// settled version of each such key of a `first_seen` target.
async fn observation_fields(
    r: &Reader<'_>,
    s: &ReadScope,
    scope: &Scope<'_>,
) -> Result<(ObservationBatch, ObservationBatch), PortError> {
    let window = format!("t BETWEEN {} AND {}", s.obs_from, s.window.to);
    let newest = parse_obs(&r.rows(&obs_select(scope, &window, "DESC")).await?)?;
    if s.first_seen.is_empty() {
        return Ok((newest, ObservationBatch::default()));
    }
    let targets: Vec<String> = s.first_seen.iter().map(|t| str_lit(&t.0)).collect();
    let filter = format!(
        "{window} AND censor_kind <> 'unsettled' AND target IN ({})",
        targets.join(", ")
    );
    let first = parse_obs(&r.rows(&obs_select(scope, &filter, "ASC")).await?)?;
    Ok((newest, first))
}

/// `committed` (see the module doc).
pub(super) async fn committed(r: &Reader<'_>, s: &ReadScope) -> Result<Prior, PortError> {
    r.ensure().await?;
    let scope = Scope {
        world: &s.world,
        kind: Some(s.world_kind),
    };
    let (observations, first_settled) = observation_fields(r, s, &scope).await?;
    let entity_first_t = parse_first_t(&r.rows(&first_t_select(&scope)).await?)?;
    let in_window = format!("t BETWEEN {} AND {}", s.window.from, s.window.to);
    let decisions = r.decisions(&scope, &in_window).await?;
    let predictions = r.predictions(&scope, &predictions_filter(s)).await?;
    let scored = parse_scored(
        &r.rows(&scored_select(&scope, s.obs_from, s.window.to))
            .await?,
    )?;
    let state = state(r, s, &scope, (&observations, &predictions)).await?;
    Ok(Prior {
        observations,
        first_settled,
        entity_first_t,
        decisions,
        predictions,
        scored,
        state: state.batch(),
        support: r.support(&s.world, "TRUE").await?,
    })
}
