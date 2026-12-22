//! A module world's build routes (`POST …/builds`, `…/promote`, `GET …/builds`) over HTTP:
//! the real router over the score stack's Postgres (a workspace in an org, serving the toy
//! module world) and the real task queue, with the signed-in user attached as the auth stack
//! attaches it. Publish authority is the custom-app domain's answer, switched in
//! [`TestApps`]; a refused caller gets 404, as decision builds give.

use super::TestApps;
use crate::control::support;
use crate::duckdb_airhouse::DuckDbAirhouse;
use crate::score_run::fixtures::{Stack, WORLD, module_yaml};
use agentic_core::delegation::TaskOutcome;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use oxy_airdynamic::gate::{GateFailure, GateReport};
use oxy_airdynamic::ports::control::Clock;
use oxy_api_airdynamic::AirdynamicState;
use oxy_api_airdynamic::builds;
use oxy_api_airdynamic::score_task::RETRYABLE;
use oxy_authz::workspace_role::EffectiveWorkspaceRole;
use oxy_authz::{CredentialContext, WorkspaceRole};
use oxy_surface_core::agent_fixture;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use sea_orm_migration::MigratorTrait;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tower::ServiceExt;
use uuid::Uuid;

const MODULE: &str = "export function observe(rows, cx) { return rows; }";

struct Clock0;

impl Clock for Clock0 {
    fn now_us(&self) -> i64 {
        0
    }
}

/// The score stack with the toy module world compiled, its workspace in an org, and the
/// routes over it.
struct Harness {
    stack: Stack,
    org: Uuid,
    apps: Arc<TestApps>,
}

/// An answer: the status and the JSON body (`null` when there is none).
struct Answer {
    status: StatusCode,
    body: Value,
}

impl Harness {
    async fn new() -> Self {
        let stack = Stack::new().await;
        stack.compile(&module_yaml()).await;
        agentic_runtime::migration::RuntimeMigrator::up(&stack.db, None)
            .await
            .expect("runtime migrator");
        let org = Uuid::new_v4();
        support::exec(
            &stack.db,
            "INSERT INTO organizations (id, name, slug) VALUES ($1, 'Org', $2)",
            vec![org.into(), format!("org-{}", org.simple()).into()],
        )
        .await;
        support::exec(
            &stack.db,
            "UPDATE workspaces SET org_id = $1 WHERE id = $2",
            vec![org.into(), stack.ws.into()],
        )
        .await;
        Self {
            stack,
            org,
            apps: TestApps::publishing(true),
        }
    }

    fn router(&self) -> Router {
        let state = AirdynamicState {
            platform: Arc::new(super::TestPlatform(self.stack.db.clone())),
            queue: Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
            airhouse: Arc::new(DuckDbAirhouse::new()),
            clock: Arc::new(Clock0),
            apps: self.apps.clone(),
        };
        Router::new().nest("/api/{workspace_id}", oxy_api_airdynamic::routes(state))
    }

    /// `POST …/worlds/{path}` as the signed-in user, on `credential` (a session when `None`).
    async fn post(
        &self,
        path: &str,
        body: &Value,
        credential: Option<CredentialContext>,
    ) -> Answer {
        let router = self.router().layer(axum::middleware::map_request(
            move |mut req: Request<Body>| {
                let credential = credential.clone();
                async move {
                    let signed_in = agent_fixture::user(credential.clone());
                    oxy_authn::attach_user(req.extensions_mut(), signed_in, credential);
                    req
                }
            },
        ));
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/{}/airdynamic/worlds/{path}", self.stack.ws))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        answer(router, req).await
    }

    /// `GET …/worlds/{WORLD}/builds` as a workspace Viewer.
    async fn list(&self) -> Answer {
        let router = self.router().layer(axum::middleware::from_fn(
            |mut req: Request<Body>, next: axum::middleware::Next| {
                req.extensions_mut()
                    .insert(EffectiveWorkspaceRole(WorkspaceRole::Viewer));
                next.run(req)
            },
        ));
        let req = Request::builder()
            .uri(format!(
                "/api/{}/airdynamic/worlds/{WORLD}/builds",
                self.stack.ws
            ))
            .body(Body::empty())
            .unwrap();
        answer(router, req).await
    }

    async fn publish(&self, world_file: &str) -> Answer {
        let body =
            json!({ "v": 1, "world_file": world_file, "module": MODULE, "commit_sha": "abc123" });
        self.post(&format!("{WORLD}/builds"), &body, None).await
    }

    async fn promote(&self, body: &Value) -> Answer {
        self.post(&format!("{WORLD}/promote"), body, None).await
    }

    async fn count(&self, sql: &str, value: sea_orm::Value) -> i64 {
        let row = self
            .stack
            .db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                sql,
                [value],
            ))
            .await
            .expect("count")
            .expect("a row");
        row.try_get("", "n").expect("n")
    }

    async fn builds(&self) -> i64 {
        let sql = "SELECT count(*) AS n FROM airdynamic_builds WHERE workspace_id = $1";
        self.count(sql, self.stack.ws.into()).await
    }

    async fn audited(&self, action: &str) -> i64 {
        let sql = "SELECT count(*) AS n FROM audit_events WHERE action = $1";
        self.count(sql, action.into()).await
    }

    async fn production(&self) -> i64 {
        let sql = "SELECT count(*) AS n FROM airdynamic_environments \
                   WHERE workspace_id = $1 AND environment = 'production'";
        self.count(sql, self.stack.ws.into()).await
    }
}

async fn answer(router: Router, req: Request<Body>) -> Answer {
    let res = router.oneshot(req).await.expect("oneshot");
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .expect("body");
    Answer {
        status,
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

fn build_of(a: &Answer) -> Uuid {
    let id = a.body["build"].as_str().expect("a build id");
    Uuid::parse_str(id).expect("a UUID")
}

fn report(passed: bool) -> GateReport {
    GateReport {
        passed,
        at: 1_766_361_600_123_456,
        steps: [100, 105],
        rows: 6,
        failures: match passed {
            true => vec![],
            false => vec![GateFailure {
                export: "observe".into(),
                why: "threw at row 3 (step 13)".into(),
            }],
        },
    }
}

/// A caller without the org's app-publish authority gets 404 from publish and promote, and
/// nothing is written. The same caller with it publishes, so the 404 is the authority's.
#[tokio::test]
async fn member_without_publish_gets_404() {
    let h = Harness::new().await;
    h.apps.may_publish.store(false, Ordering::SeqCst);
    let refused = h.publish(&module_yaml()).await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.body);
    assert_eq!(refused.body["code"], "airdynamic_not_found");
    let refused = h.promote(&json!({ "v": 1 })).await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.body);
    assert_eq!(h.builds().await, 0, "no build row");
    assert!(h.apps.puts.lock().unwrap().is_empty(), "nothing stored");
    assert_eq!(h.audited("airdynamic.build.published").await, 0);

    h.apps.may_publish.store(true, Ordering::SeqCst);
    let a = h.publish(&module_yaml()).await;
    assert_eq!(a.status, StatusCode::CREATED, "{}", a.body);
    assert_eq!(a.body["matches_compiled"], true, "{}", a.body);
    assert_eq!(h.builds().await, 1);
    assert_eq!(h.audited("airdynamic.build.published").await, 1);
    let metadata = h
        .stack
        .db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT metadata::text AS m, org_id FROM audit_events \
             WHERE action = 'airdynamic.build.published'",
            [],
        ))
        .await
        .unwrap()
        .unwrap();
    let m: String = metadata.try_get("", "m").unwrap();
    let org: Option<Uuid> = metadata.try_get("", "org_id").unwrap();
    assert_eq!(org, Some(h.org));
    let m: Value = serde_json::from_str(&m).unwrap();
    assert_eq!(m["world"], WORLD);
    assert_eq!(m["build"], a.body["build"]);
    assert_eq!(m["environment"], "staging");
}

/// A sandbox agent token is refused both writes with 403 `sandbox_token_refused`, before any
/// authority check or write.
#[tokio::test]
async fn sandbox_agent_is_refused() {
    let h = Harness::new().await;
    let agent = agent_fixture::credential(Uuid::from_u128(0x70), h.org, Uuid::nil(), h.stack.ws);
    let body = json!({ "v": 1, "world_file": module_yaml(), "module": MODULE });
    let a = h
        .post(&format!("{WORLD}/builds"), &body, Some(agent.clone()))
        .await;
    assert_eq!(a.status, StatusCode::FORBIDDEN, "{}", a.body);
    assert_eq!(a.body["code"], "sandbox_token_refused");
    let a = h
        .post(&format!("{WORLD}/promote"), &json!({}), Some(agent))
        .await;
    assert_eq!(a.status, StatusCode::FORBIDDEN, "{}", a.body);
    assert_eq!(a.body["code"], "sandbox_token_refused");
    assert_eq!(h.builds().await, 0);
    assert!(h.apps.puts.lock().unwrap().is_empty());
}

/// A world file that differs from the compiled one publishes, flagged, and promote refuses it
/// (409 `build_mismatch`), even with a passing verdict. Production pointed at it some other
/// way (a build promoted before the world changed) makes a score run fail `BuildMismatch`,
/// retryable (a matching publish fixes it).
#[tokio::test]
async fn publish_answers_matches_compiled_false_on_a_changed_world() {
    let h = Harness::new().await;
    let changed = module_yaml().replace("support: [0, .inf]", "support: [0, 1000]");
    assert_ne!(changed, module_yaml());
    let a = h.publish(&changed).await;
    assert_eq!(a.status, StatusCode::CREATED, "{}", a.body);
    assert_eq!(a.body["matches_compiled"], false, "{}", a.body);
    let build = build_of(&a);

    builds::record_gate(&h.stack.db, build, &report(true))
        .await
        .unwrap();
    let p = h.promote(&json!({ "v": 1, "build": build })).await;
    assert_eq!(p.status, StatusCode::CONFLICT, "{}", p.body);
    assert_eq!(p.body["error"], "build_mismatch");
    let hint = p.body["hint"].as_str().unwrap_or_default();
    assert!(hint.contains("oxyc airdynamic builds"), "{hint}");
    assert_eq!(h.production().await, 0, "production did not move");
    assert_eq!(h.audited("airdynamic.build.promoted").await, 0);

    h.stack
        .db
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "INSERT INTO airdynamic_environments (workspace_id, world, environment, build_id, served_at) \
             VALUES ($1, $2, 'production', $3, now())",
            [h.stack.ws.into(), WORLD.into(), build.into()],
        ))
        .await
        .unwrap();
    let why = match h.stack.run_task().await {
        TaskOutcome::Failed(why) => why,
        other => panic!("expected a failure, got {other:?}"),
    };
    assert!(why.starts_with(&format!("{RETRYABLE}: ")), "{why}");
    assert!(
        why.contains(&format!("build {build} has schema hash")),
        "{why}"
    );
    assert!(h.stack.policy_retries(&why), "the queue retries {why}");
}

/// A promote of a build the gate has not passed is 409 `build_not_served` with its verdict
/// (`null` before the gate ran), and production does not move.
#[tokio::test]
async fn promote_unserved_is_409_and_moves_nothing() {
    let h = Harness::new().await;
    let a = h.publish(&module_yaml()).await;
    assert_eq!(a.status, StatusCode::CREATED, "{}", a.body);
    let build = build_of(&a);

    let p = h.promote(&json!({ "v": 1 })).await;
    assert_eq!(p.status, StatusCode::CONFLICT, "{}", p.body);
    assert_eq!(p.body["error"], "build_not_served");
    assert_eq!(p.body["gate"], Value::Null, "the gate has not run");
    let hint = p.body["hint"].as_str().unwrap_or_default();
    assert!(hint.contains("publish it again"), "{hint}");

    builds::record_gate(&h.stack.db, build, &report(false))
        .await
        .unwrap();
    let p = h.promote(&json!({ "v": 1, "build": build })).await;
    assert_eq!(p.status, StatusCode::CONFLICT, "{}", p.body);
    assert_eq!(p.body["error"], "build_not_served");
    assert_eq!(p.body["gate"], serde_json::to_value(report(false)).unwrap());

    assert_eq!(h.production().await, 0, "production did not move");
    assert_eq!(h.audited("airdynamic.build.promoted").await, 0);
}

/// The route's world and the file's must agree; a bad version, an unknown build and an
/// `observe: exact` world are each refused with their own status.
#[tokio::test]
async fn publish_and_promote_refusals() {
    let h = Harness::new().await;
    let other = module_yaml().replace("name: toy", "name: other");
    let a = h.publish(&other).await;
    assert_eq!(a.status, StatusCode::BAD_REQUEST, "{}", a.body);
    assert_eq!(a.body["code"], "airdynamic_world_mismatch");

    let body = json!({ "v": 2, "world_file": module_yaml(), "module": MODULE });
    let a = h.post(&format!("{WORLD}/builds"), &body, None).await;
    assert_eq!(a.status, StatusCode::BAD_REQUEST, "{}", a.body);
    assert_eq!(a.body["code"], "unsupported_version");

    let exact = module_yaml().replace("module: ./toy.world.ts", "observe: exact");
    let a = h.publish(&exact).await;
    assert_eq!(a.status, StatusCode::BAD_REQUEST, "{}", a.body);
    assert_eq!(a.body["code"], "airdynamic_invalid_build");

    let a = h.promote(&json!({ "build": Uuid::new_v4() })).await;
    assert_eq!(a.status, StatusCode::NOT_FOUND, "{}", a.body);
    assert_eq!(h.builds().await, 0, "nothing was written");
}

/// A module of the largest size gets past the route's body limit (axum's default is 2 MiB).
#[tokio::test]
async fn an_eight_mib_module_is_not_refused_by_the_body_limit() {
    let h = Harness::new().await;
    let module = format!(
        "{MODULE}//{}",
        "x".repeat(builds::MAX_MODULE_BYTES - MODULE.len() - 2)
    );
    assert_eq!(module.len(), builds::MAX_MODULE_BYTES);
    let body = json!({ "v": 1, "world_file": module_yaml(), "module": module });
    let a = h.post(&format!("{WORLD}/builds"), &body, None).await;
    assert_eq!(a.status, StatusCode::CREATED, "{}", a.body);
}

/// The list answers each build with its gate and the environments serving it, newest first.
#[tokio::test]
async fn list_answers_the_builds() {
    let h = Harness::new().await;
    let first = build_of(&h.publish(&module_yaml()).await);
    builds::record_gate(&h.stack.db, first, &report(true))
        .await
        .unwrap();
    let second = build_of(&h.publish(&module_yaml()).await);
    let a = h.list().await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    let rows = a.body.as_array().expect("an array");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["build"], json!(second));
    assert_eq!(rows[0]["environments"], json!(["staging"]));
    assert_eq!(rows[0]["gate"], Value::Null);
    assert_eq!(rows[1]["build"], json!(first));
    assert_eq!(rows[1]["gate"]["passed"], true);
    assert_eq!(rows[1]["commit_sha"], "abc123");
}
