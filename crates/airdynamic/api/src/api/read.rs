//! `GET …/worlds`, `…/worlds/{world}`, `…/{world}/scores`, `…/{world}/coverage` and
//! `…/{world}/checks`: the read routes (design §10.3, plan S12), guarded by
//! `AirdynamicReader` (`Action::AirdynamicRead`, any workspace role). The queries are in
//! `crate::read`; each handler parses, calls one and serializes.
//!
//! A per-world read loads the world at the promoted revision first, as the write routes do:
//! unknown is 404, not compiled 503. A workspace with no Airhouse is 409
//! `airdynamic_no_airhouse`; a bad query string is 400 `airdynamic_bad_frame`.

use super::{AirdynamicState, errors};
use crate::read::checks::{self, ChecksQuery};
use crate::read::{RouteReader, Slice, coverage, scores, worlds};
use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use oxy_access::role_guards::AirdynamicReader;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::CompiledWorld;
use oxy_airdynamic::run_error::RunError;
use sea_orm::DatabaseConnection;
use serde::Serialize;
use uuid::Uuid;

fn reader(state: &AirdynamicState, ws: Uuid) -> RouteReader<'_> {
    RouteReader {
        sql: &*state.airhouse,
        ws,
    }
}

fn answer<T: Serialize>(out: Result<T, RunError>, world: &str) -> Response {
    match out {
        Ok(v) => Json(v).into_response(),
        Err(e) => errors::run_error(e, world),
    }
}

fn port<T>(out: Result<T, PortError>) -> Result<T, RunError> {
    out.map_err(RunError::Port)
}

/// A connection and the world compiled at the promoted revision.
async fn world_db(
    state: &AirdynamicState,
    ws: Uuid,
    world: &str,
) -> Result<(DatabaseConnection, CompiledWorld), Response> {
    let db = state.connect().await?;
    match state.recorder(db.clone()).world(ws, world).await {
        Ok(compiled) => Ok((db, compiled)),
        Err(e) => Err(errors::run_error(e, world)),
    }
}

/// The targets `w` declares a `value_weight` for.
fn weighted(w: &CompiledWorld) -> Vec<&str> {
    let targets = w.def.targets.iter();
    targets
        .filter(|t| t.value_weight.is_some())
        .map(|t| t.name.as_str())
        .collect()
}

/// The query string, or the coded 400 a bad one gets.
fn query<T>(q: Result<Query<T>, QueryRejection>) -> Result<T, Response> {
    q.map(|Query(q)| q)
        .map_err(|e| errors::bad_frame(e.body_text()))
}

/// `GET /airdynamic/worlds`: every world at the promoted revision.
pub async fn get_worlds(
    State(state): State<AirdynamicState>,
    _guard: AirdynamicReader,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let db = match state.connect().await {
        Ok(db) => db,
        Err(res) => return res,
    };
    let out = worlds::read(&db, &reader(&state, workspace_id), None).await;
    answer(out, "")
}

/// `GET /airdynamic/worlds/{world}`: one world, with its definition. Loaded first as the
/// other per-world reads are, so a drifted definition is 503 here too.
pub async fn get_world(
    State(state): State<AirdynamicState>,
    _guard: AirdynamicReader,
    Path((workspace_id, world)): Path<(Uuid, String)>,
) -> Response {
    let db = match world_db(&state, workspace_id, &world).await {
        Ok((db, _)) => db,
        Err(res) => return res,
    };
    let out = worlds::read(&db, &reader(&state, workspace_id), Some(&world)).await;
    answer(out.map(|mut w| w.pop()), &world)
}

/// `GET /airdynamic/worlds/{world}/scores?target&producer&horizon&backfill=false`.
pub async fn get_scores(
    State(state): State<AirdynamicState>,
    _guard: AirdynamicReader,
    Path((workspace_id, world)): Path<(Uuid, String)>,
    q: Result<Query<Slice>, QueryRejection>,
) -> Response {
    let slice = match query(q) {
        Ok(s) => s,
        Err(res) => return res,
    };
    let compiled = match world_db(&state, workspace_id, &world).await {
        Ok((_, w)) => w,
        Err(res) => return res,
    };
    let r = reader(&state, workspace_id);
    let out = scores::read(&r, &world, &slice, &weighted(&compiled)).await;
    answer(port(out), &world)
}

/// `GET /airdynamic/worlds/{world}/coverage?target&producer&horizon&backfill=false`.
pub async fn get_coverage(
    State(state): State<AirdynamicState>,
    _guard: AirdynamicReader,
    Path((workspace_id, world)): Path<(Uuid, String)>,
    q: Result<Query<Slice>, QueryRejection>,
) -> Response {
    let slice = match query(q) {
        Ok(s) => s,
        Err(res) => return res,
    };
    if let Err(res) = world_db(&state, workspace_id, &world).await {
        return res;
    }
    let out = coverage::read(&reader(&state, workspace_id), &world, &slice).await;
    answer(port(out), &world)
}

/// `GET /airdynamic/worlds/{world}/checks?run=<run_id>[&detail=true]`: the run's summary, or
/// with `detail` its Airhouse rows as `{ rows, truncated }` (at most 1,000).
pub async fn get_checks(
    State(state): State<AirdynamicState>,
    _guard: AirdynamicReader,
    Path((workspace_id, world)): Path<(Uuid, String)>,
    q: Result<Query<ChecksQuery>, QueryRejection>,
) -> Response {
    let q = match query(q) {
        Ok(q) => q,
        Err(res) => return res,
    };
    let db = match world_db(&state, workspace_id, &world).await {
        Ok((db, _)) => db,
        Err(res) => return res,
    };
    if q.detail {
        let out = checks::detail(&reader(&state, workspace_id), &world, &q.run).await;
        return answer(port(out), &world);
    }
    let out = checks::summary(&db, workspace_id, &world, &q.run).await;
    answer(port(out), &world)
}
