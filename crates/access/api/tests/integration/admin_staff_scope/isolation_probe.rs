//! `/admin/isolation-probe`: queuing the probe and reading its run back. The
//! org of a workspace is the only thing that narrows it: a missing workspace,
//! an org-less one and another tenant's all answer the 404 a missing one does,
//! the flag answers 409 only once the caller's reach is settled, and a
//! rejected request queues nothing.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use oxy_api_admin::isolation_probe::{
    ISOLATION_PROBE_KIND, IsolationProbeRequest, ProbeState, read, start,
};
use oxy_shared::feature_flags::{FeatureFlags, FlagScope, ISOLATION_PROBE};
use sea_orm::{DatabaseBackend, DatabaseConnection, FromQueryResult, Statement};
use serde_json::json;
use uuid::Uuid;

use super::fixture::{World, reply, scope_of, world};

/// A flag reader that answers `on` for `isolation_probe` and nothing else.
struct Flag(bool);

impl FeatureFlags for Flag {
    fn enabled(&self, key: &'static str, _scope: FlagScope) -> bool {
        key == ISOLATION_PROBE && self.0
    }
    fn rollout_on(&self, _flag: &'static str) -> bool {
        false
    }
}

static ON: Flag = Flag(true);
static OFF: Flag = Flag(false);

fn state(flags: &'static dyn FeatureFlags) -> State<ProbeState> {
    State(ProbeState {
        queue: Arc::new(agentic_runtime::run_queue::DurableRunQueue::new(Arc::new(
            oxy_airconductor::task_queue::DurableTaskQueue,
        ))),
        flags,
    })
}

fn request(workspace: Uuid) -> IsolationProbeRequest {
    serde_json::from_value(json!({ "workspace_id": workspace })).unwrap()
}

#[derive(FromQueryResult)]
struct Count {
    n: i64,
}

async fn probe_runs(db: &DatabaseConnection) -> i64 {
    Count::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        format!(
            "SELECT COUNT(*) AS n FROM agentic_runs WHERE source_type = '{ISOLATION_PROBE_KIND}'"
        ),
    ))
    .one(db)
    .await
    .unwrap()
    .unwrap()
    .n
}

async fn queue_rows(db: &DatabaseConnection) -> i64 {
    Count::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) AS n FROM agentic_task_queue".to_string(),
    ))
    .one(db)
    .await
    .unwrap()
    .unwrap()
    .n
}

async fn queue(
    w: &World,
    caller: &oxy_authz::AuthenticatedUser,
    flags: &'static dyn FeatureFlags,
    request: IsolationProbeRequest,
) -> super::fixture::Reply {
    let scope = scope_of(&w.db, caller).await;
    reply(start(state(flags), scope, Ok(Json(request))).await).await
}

#[tokio::test]
async fn off_for_the_org_is_a_409_and_queues_nothing() {
    let w = world().await;
    let answer = queue(&w, &w.unbounded, &OFF, request(w.ws_a)).await;
    assert_eq!(answer.status, StatusCode::CONFLICT, "{}", answer.body);
    assert_eq!(answer.body["code"], json!("flag_off"));
    assert_eq!(probe_runs(&w.db).await, 0);
    assert_eq!(queue_rows(&w.db).await, 0);
}

#[tokio::test]
async fn a_workspace_the_grant_does_not_reach_is_a_404_even_with_the_flag_on() {
    let w = world().await;
    for (what, ws) in [
        ("another tenant's", w.ws_b),
        ("one with no org", w.ws_orphan),
        ("one that does not exist", Uuid::new_v4()),
    ] {
        let answer = queue(&w, &w.bounded, &ON, request(ws)).await;
        assert_eq!(
            answer.status,
            StatusCode::NOT_FOUND,
            "{what}: {}",
            answer.body
        );
    }
    assert_eq!(probe_runs(&w.db).await, 0);
}

#[tokio::test]
async fn a_request_out_of_bounds_is_a_400_and_queues_nothing() {
    let w = world().await;
    let mut bad = request(w.ws_a);
    bad.execs = 0;
    let answer = queue(&w, &w.bounded, &ON, bad).await;
    assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{}", answer.body);
    assert_eq!(answer.body["code"], json!("invalid_probe"));
    assert_eq!(probe_runs(&w.db).await, 0);
}

#[tokio::test]
async fn a_probe_is_queued_as_a_run_and_read_back_only_within_reach() {
    let w = world().await;
    let answer = queue(&w, &w.bounded, &ON, request(w.ws_a)).await;
    assert_eq!(answer.status, StatusCode::ACCEPTED, "{}", answer.body);
    let run_id = answer.body["run_id"]
        .as_str()
        .expect("a run id")
        .to_string();
    assert_eq!(probe_runs(&w.db).await, 1);
    assert_eq!(queue_rows(&w.db).await, 1);

    let read_as = |user| {
        let (db, run_id) = (w.db.clone(), run_id.clone());
        async move { reply(read(scope_of(&db, user).await, Path(run_id)).await).await }
    };
    let own = read_as(&w.bounded).await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    assert_eq!(own.body["status"], json!("running"));
    assert_eq!(own.body["metadata"]["trigger"], json!("staff"));
    assert_eq!(own.body["metadata"]["min_level"], json!("microvm"));
    assert_eq!(read_as(&w.unbounded).await.status, StatusCode::OK);

    // Another org's grant is told the run does not exist, as for a missing one.
    let other = seed_other_grant(&w).await;
    assert_eq!(
        reply(read(scope_of(&w.db, &other).await, Path(run_id.clone())).await)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn only_a_probe_run_can_be_read_through_the_probe_route() {
    let w = world().await;
    agentic_runtime::crud::runs::insert_run(
        &w.db,
        "not-a-probe",
        "compile main",
        None,
        "compile",
        None,
        w.ws_a,
    )
    .await
    .expect("seed run");
    let answer = reply(
        read(
            scope_of(&w.db, &w.unbounded).await,
            Path("not-a-probe".into()),
        )
        .await,
    )
    .await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND, "{}", answer.body);
    let missing = reply(read(scope_of(&w.db, &w.unbounded).await, Path("nope".into())).await).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

/// A grant bounded to org B only.
async fn seed_other_grant(w: &World) -> oxy_authz::AuthenticatedUser {
    let email = "other@staff-scope.test";
    let user = super::fixture::seed_user(&w.db, email).await;
    super::fixture::grant(&w.db, email, Some(&[w.org_b])).await;
    user
}
