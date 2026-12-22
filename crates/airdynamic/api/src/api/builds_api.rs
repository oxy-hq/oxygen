//! A module world's builds (design §9.3; plan 5, Task 6): `oxyc airdynamic publish` and
//! `promote`, and the list of a world's builds. Transport only; [`crate::builds`] owns the
//! checks and the writes.
//!
//! - `POST …/worlds/{world}/builds` `{ v: 1, world_file, module, commit_sha? }` →
//!   `201 { build, schema_hash, matches_compiled }`: staging serves the new build once its
//!   replay gate passes.
//! - `POST …/worlds/{world}/promote` `{ v: 1, build? }` → `200 { build, environment:
//!   "production" }`; `409 { error: "build_not_served", hint, gate }` while the gate has not
//!   passed, `409 { error: "build_mismatch", hint }` for a build of another world file than
//!   the compiled one.
//! - `GET …/worlds/{world}/builds` → `200 [BuildRow]`, newest first.
//!
//! Publish and promote change the code a world's production runs, so they mirror decision
//! builds (`oxy-api-decision`'s `decision_builds`): a sandbox agent token is refused
//! (`RefuseSandboxAgent`), the caller needs the org's app-publish authority
//! (`DecisionApps::may_publish`, answered 404 when refused), and each writes an audit row,
//! `airdynamic.build.published` / `airdynamic.build.promoted`. A preview refuses both
//! (`preview_read_only::REFUSED`). The list is a read: `AirdynamicReader`, as the other reads.

use super::{AirdynamicState, errors};
use crate::builds::{self, BuildError, PublishBuild, Publisher};
use agentic_runtime::run_queue::DurableRunQueue;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use oxy_access::Caller;
use oxy_access::role_guards::AirdynamicReader;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use sea_orm::DatabaseConnection;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// `POST …/promote`'s body.
#[derive(Debug, Default, Deserialize)]
pub struct PromoteBuild {
    /// The build to serve in production; staging's when absent.
    #[serde(default)]
    pub build: Option<Uuid>,
}

/// What a promote answers.
#[derive(Debug, Serialize)]
pub struct Promoted {
    pub build: Uuid,
    pub environment: &'static str,
}

/// A body with its version: `v` absent or `1`; anything else is refused, so a future client
/// meets a clear error rather than a silent downgrade.
#[derive(Deserialize)]
struct Versioned<T> {
    #[serde(default)]
    v: Option<serde_json::Value>,
    #[serde(flatten)]
    body: T,
}

fn versioned<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Response> {
    let parsed: Versioned<T> = serde_json::from_slice(bytes)
        .map_err(|e| errors::bad_frame(format!("invalid request body: {e}")))?;
    match parsed.v {
        Some(v) if v != json!(1) => Err(errors::unsupported_version(&v)),
        _ => Ok(parsed.body),
    }
}

/// The database and the workspace's org, once the caller may publish there; the 404 when
/// they may not, or the workspace is in no org.
async fn authorized(
    state: &AirdynamicState,
    actor: &RequestActor,
    ws: Uuid,
    world: &str,
) -> Result<(DatabaseConnection, Uuid), Response> {
    let db = state.connect().await?;
    let org = match builds::org_of(&db, ws).await {
        Ok(Some(org)) => org,
        Ok(None) => return Err(errors::not_found(world)),
        Err(e) => return Err(errors::unavailable(e)),
    };
    let caller = Caller::from_user(&actor.user);
    match state.apps.may_publish(&db, &caller, org).await {
        true => Ok((db, org)),
        false => Err(errors::not_found(world)),
    }
}

/// The audit row a publish or promote writes: who, which world and build, where.
fn entry(
    actor: &RequestActor,
    action: &'static str,
    (org_id, ws): (Uuid, Uuid),
    (world, build, environment): (&str, Uuid, &'static str),
) -> AuditEntry {
    AuditEntry::for_request(actor, action)
        .org(org_id)
        .workspace(ws)
        .target("airdynamic_world", world, world)
        .environment(environment)
        .metadata(json!({ "world": world, "build": build, "environment": environment }))
}

/// `POST /airdynamic/worlds/{world}/builds`. A world file naming another world than `{world}`
/// is refused (400 `airdynamic_world_mismatch`) before anything is written.
pub async fn post_build(
    State(state): State<AirdynamicState>,
    _: RefuseSandboxAgent,
    actor: RequestActor,
    Path((ws, world)): Path<(Uuid, String)>,
    body: Bytes,
) -> Response {
    let req: PublishBuild = match versioned(&body) {
        Ok(b) => b,
        Err(res) => return res,
    };
    if let Some(named) = builds::world_named(&req).filter(|n| *n != world) {
        return errors::world_mismatch(&world, &named);
    }
    let (db, org) = match authorized(&state, &actor, ws, &world).await {
        Ok(a) => a,
        Err(res) => return res,
    };
    let who = Publisher {
        workspace_id: ws,
        user_id: actor.user.id,
    };
    let queue = DurableRunQueue::new(state.queue.clone());
    match builds::publish(&db, &*state.apps, &queue, &who, req).await {
        Ok(p) => {
            let at = (&*world, p.build, "staging");
            let e = entry(&actor, "airdynamic.build.published", (org, ws), at);
            audit::record_best_effort(&db, e).await;
            (StatusCode::CREATED, Json(p)).into_response()
        }
        Err(e) => errors::build_error(e, &world),
    }
}

/// `POST /airdynamic/worlds/{world}/promote`: production serves the named build, or
/// staging's, once its gate passed. An empty body promotes staging's.
pub async fn post_promote(
    State(state): State<AirdynamicState>,
    _: RefuseSandboxAgent,
    actor: RequestActor,
    Path((ws, world)): Path<(Uuid, String)>,
    body: Bytes,
) -> Response {
    let req: PromoteBuild = match body.is_empty() {
        true => PromoteBuild::default(),
        false => match versioned(&body) {
            Ok(b) => b,
            Err(res) => return res,
        },
    };
    let (db, org) = match authorized(&state, &actor, ws, &world).await {
        Ok(a) => a,
        Err(res) => return res,
    };
    match builds::promote(&db, ws, &world, req.build).await {
        Ok(build) => {
            let e = entry(
                &actor,
                "airdynamic.build.promoted",
                (org, ws),
                (&world, build, "production"),
            );
            audit::record_best_effort(&db, e).await;
            let environment = "production";
            (StatusCode::OK, Json(Promoted { build, environment })).into_response()
        }
        Err(BuildError::NotServed) => match builds::gate_of(&db, ws, &world, req.build).await {
            Ok(gate) => errors::not_served(&world, gate),
            Err(e) => errors::unavailable(e),
        },
        Err(e) => errors::build_error(e, &world),
    }
}

/// `GET /airdynamic/worlds/{world}/builds`: the world's builds, newest first, each with its
/// gate and the environments serving it. An unknown world has none.
pub async fn get_builds(
    State(state): State<AirdynamicState>,
    _guard: AirdynamicReader,
    Path((ws, world)): Path<(Uuid, String)>,
) -> Response {
    let db = match state.connect().await {
        Ok(db) => db,
        Err(res) => return res,
    };
    match builds::list(&db, ws, &world).await {
        Ok(rows) => Json(rows).into_response(),
        Err(e) => errors::unavailable(e),
    }
}
