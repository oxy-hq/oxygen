//! `POST …/worlds/{world}/predictions` and `…/decisions`: the HTTP producer (design §10.3).
//!
//! Bodies are columnar JSON, one array per field of `ProducerRows` / `DecisionRows`, named in
//! `snake_case`; a decision names its series by `target` and `entity`, as a prediction
//! does. The optional columns (`point`, `prob`, `epistemic_sd`; `recommended`,
//! `propensity`, `arm`) may be left out, which means `null` on every row. A frame whose
//! arrays disagree in length is 400 `airdynamic_bad_frame`, before anything is read.
//!
//! The answer is `{ accepted, rejected: [{ row, code, message }] }`; a rejected row's `code`
//! is [`issue_code`], a wire contract.

use super::{AirdynamicState, errors};
use crate::record::HttpDecisions;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use oxy_access::role_guards::AirdynamicRecorder;
use oxy_airdynamic::batch::{FeatureId, SeriesKey};
use oxy_airdynamic::error::{IssueCode, KernelError, check_len};
use oxy_airdynamic::ports::RecordOutcome;
use oxy_airdynamic::rows::{DecisionRows, ProducerRows};
use oxy_airdynamic::run_error::RunError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

/// A producer's rows as the HTTP body carries them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PredictionFrame {
    pub producer: String,
    pub target: Vec<String>,
    pub entity: Vec<String>,
    pub t: Vec<i64>,
    pub issued_at: Vec<i64>,
    pub model_version: Vec<String>,
    pub config_hash: Vec<String>,
    pub levels: Vec<f64>,
    pub q: Vec<f64>,
    #[serde(default)]
    pub point: Option<Vec<Option<f64>>>,
    #[serde(default)]
    pub prob: Option<Vec<Option<f64>>>,
    #[serde(default)]
    pub epistemic_sd: Option<Vec<Option<f64>>>,
    #[serde(default)]
    pub features: BTreeMap<String, Vec<f64>>,
    #[serde(default)]
    pub feature_available_at: BTreeMap<String, Vec<Option<i64>>>,
}

/// A writer's decisions as the HTTP body carries them: each row's series as its `target` and
/// `entity`, as a prediction names it. The server builds the series key
/// (`SeriesKey::new(world, target, entity)`); a caller never composes it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionFrame {
    pub target: Vec<String>,
    pub entity: Vec<String>,
    pub t: Vec<i64>,
    pub action: Vec<String>,
    #[serde(default)]
    pub recommended: Option<Vec<Option<f64>>>,
    pub taken: Vec<f64>,
    #[serde(default)]
    pub propensity: Option<Vec<Option<f64>>>,
    #[serde(default)]
    pub arm: Option<Vec<Option<String>>>,
    pub policy_version: Vec<String>,
}

/// A frame that is not one batch of rows.
#[derive(Debug)]
pub struct FrameError(pub String);

impl From<KernelError> for FrameError {
    fn from(e: KernelError) -> Self {
        Self(e.to_string())
    }
}

fn arcs(v: Vec<String>) -> Vec<Arc<str>> {
    v.into_iter().map(Arc::from).collect()
}

fn ids<T: for<'a> From<&'a str>>(v: Vec<String>) -> Vec<T> {
    v.iter().map(|s| T::from(s.as_str())).collect()
}

/// An optional column as one value per row: left out is `null` on every row.
fn or_nulls<T: Clone>(col: Option<Vec<Option<T>>>, n: usize) -> Vec<Option<T>> {
    col.unwrap_or_else(|| vec![None; n])
}

fn by_feature<V>(m: BTreeMap<String, V>) -> BTreeMap<FeatureId, V> {
    m.into_iter()
        .map(|(k, v)| (FeatureId(Arc::from(k)), v))
        .collect()
}

impl TryFrom<PredictionFrame> for ProducerRows {
    type Error = FrameError;

    fn try_from(f: PredictionFrame) -> Result<Self, FrameError> {
        let n = f.target.len();
        let rows = ProducerRows {
            producer: Arc::from(f.producer),
            target: ids(f.target),
            entity: arcs(f.entity),
            t: f.t,
            issued_at: f.issued_at,
            model_version: arcs(f.model_version),
            config_hash: arcs(f.config_hash),
            levels: f.levels,
            q: f.q,
            point: or_nulls(f.point, n),
            prob: or_nulls(f.prob, n),
            epistemic_sd: or_nulls(f.epistemic_sd, n),
            features: by_feature(f.features),
            feature_available_at: by_feature(f.feature_available_at),
        };
        rows.check_shape()?;
        Ok(rows)
    }
}

/// A decision frame posted to one world, whose name the series keys are built from.
pub struct WorldDecisions<'a>(pub &'a str, pub DecisionFrame);

impl TryFrom<WorldDecisions<'_>> for HttpDecisions {
    type Error = FrameError;

    fn try_from(WorldDecisions(world, f): WorldDecisions<'_>) -> Result<Self, FrameError> {
        let n = f.target.len();
        check_len("entity", n, f.entity.len())?;
        let series: Vec<SeriesKey> = (f.target.iter().zip(&f.entity))
            .map(|(t, e)| SeriesKey::new(world, t, e))
            .collect();
        let arm = or_nulls(f.arm, n).into_iter().map(|a| a.map(Arc::from));
        let rows = DecisionRows {
            series,
            t: f.t,
            action: ids(f.action),
            recommended: or_nulls(f.recommended, n),
            taken: f.taken,
            propensity: or_nulls(f.propensity, n),
            arm: arm.collect(),
            policy_version: arcs(f.policy_version),
        };
        rows.check_shape()?;
        Ok(HttpDecisions {
            target: f.target,
            rows,
        })
    }
}

/// A rejected row's code on the wire: one `snake_case` name per [`IssueCode`].
pub fn issue_code(c: IssueCode) -> &'static str {
    match c {
        IssueCode::NanValue => "nan_value",
        IssueCode::LoAboveHi => "lo_above_hi",
        IssueCode::NonMonotoneQuantiles => "non_monotone_quantiles",
        IssueCode::QuantileOutsideSupport => "quantile_outside_support",
        IssueCode::ObsOutsideSupport => "obs_outside_support",
        IssueCode::Leak => "leak",
        IssueCode::AfterSettled => "after_settled",
        IssueCode::NegativeHorizon => "negative_horizon",
        IssueCode::DuplicateId => "duplicate_id",
    }
}

#[derive(Debug, Serialize)]
pub struct RejectedRow {
    pub row: u32,
    pub code: &'static str,
    pub message: &'static str,
}

#[derive(Debug, Serialize)]
pub struct RecordResponse {
    pub accepted: u32,
    pub rejected: Vec<RejectedRow>,
}

impl From<RecordOutcome> for RecordResponse {
    fn from(o: RecordOutcome) -> Self {
        let rejected = o.rejected.into_iter().map(|r| RejectedRow {
            row: r.row,
            code: issue_code(r.code),
            message: r.code.reason(),
        });
        Self {
            accepted: o.accepted,
            rejected: rejected.collect(),
        }
    }
}

/// The body as rows, or the response a bad one gets: past the body limit is a coded 413 of
/// its own, anything else unreadable a bad frame.
fn rows_of<F, R>(
    body: Result<Json<F>, JsonRejection>,
    into: impl FnOnce(F) -> Result<R, FrameError>,
) -> Result<R, Response> {
    let Json(frame) = body.map_err(|e| match e.status() {
        StatusCode::PAYLOAD_TOO_LARGE => errors::body_too_large(),
        _ => errors::bad_frame(e.body_text()),
    })?;
    into(frame).map_err(|FrameError(why)| errors::bad_frame(why))
}

fn answer(out: Result<RecordOutcome, RunError>, world: &str) -> Response {
    match out {
        Ok(o) => Json(RecordResponse::from(o)).into_response(),
        Err(e) => errors::run_error(e, world),
    }
}

/// `POST /airdynamic/worlds/{world}/predictions`: records a producer's rows as one ingest run
/// of `world`, source `http`. `_guard` is the check: `Action::AirdynamicRecord`.
pub async fn post_predictions(
    State(state): State<AirdynamicState>,
    _guard: AirdynamicRecorder,
    Path((workspace_id, world)): Path<(Uuid, String)>,
    body: Result<Json<PredictionFrame>, JsonRejection>,
) -> Response {
    let rows = match rows_of(body, ProducerRows::try_from) {
        Ok(rows) => rows,
        Err(res) => return res,
    };
    let db = match state.connect().await {
        Ok(db) => db,
        Err(res) => return res,
    };
    let out = state
        .recorder(db)
        .predictions(workspace_id, &world, rows)
        .await;
    answer(out, &world)
}

/// `POST /airdynamic/worlds/{world}/decisions`: records decisions as one ingest run of
/// `world`. `_guard` is the check: `Action::AirdynamicRecord`.
pub async fn post_decisions(
    State(state): State<AirdynamicState>,
    _guard: AirdynamicRecorder,
    Path((workspace_id, world)): Path<(Uuid, String)>,
    body: Result<Json<DecisionFrame>, JsonRejection>,
) -> Response {
    let rows = match rows_of(body, |f| HttpDecisions::try_from(WorldDecisions(&world, f))) {
        Ok(rows) => rows,
        Err(res) => return res,
    };
    let db = match state.connect().await {
        Ok(db) => db,
        Err(res) => return res,
    };
    let out = state
        .recorder(db)
        .http_decisions(workspace_id, &world, rows)
        .await;
    answer(out, &world)
}
