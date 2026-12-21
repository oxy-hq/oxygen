//! `ctx.tasks.enqueue` through the real host and `oxy-server`'s project
//! context, onto the durable task queue, against Postgres
//! (`host/tasks_op.rs`): the task is a `task`-trigger run of the app's own
//! function in the caller's environment, carrying its wake and no body; a
//! second enqueue with the key while the first is live joins it; a target the
//! environment's build lacks, or does not mark `"task": true` there, is
//! refused before anything is queued; a read-only host queues nothing; an
//! app's environment holds at most `MAX_LIVE_TASKS` live tasks; any task a
//! task's run queues waits at least `MIN_TASK_RUN_ENQUEUE_DELAY_SECS`.

use std::sync::Arc;

use entity::{app_functions, apps};
use oxy_custom_apps_host::host::tasks_op::{
    MAX_LIVE_TASKS, MAX_TASK_ENQUEUES_PER_INVOCATION, MIN_TASK_RUN_ENQUEUE_DELAY_SECS,
};
use oxy_custom_apps_host::host::{FunctionCapabilities, ProjectFunctionHost, into_arc};
use oxy_custom_apps_runtime::env_policy::EnvPolicy;
use oxy_custom_apps_runtime::function_ctx::InvocationIdentity;
use oxy_custom_apps_runtime::function_host::FunctionHost;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use oxy_surface_core::operating_graph::reach::Reach;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseBackend, DatabaseConnection,
    EntityTrait, Statement,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::app_environments::{seed_app, seed_build, set_pointer};
use crate::common::{Schema, fresh_db};
use crate::staging_homes_fixture::{Workspace, duck, production, staging, workspace};

async fn seed_function(db: &DatabaseConnection, app: Uuid, build: Uuid, name: &str, entry: Value) {
    app_functions::ActiveModel {
        id: Set(Uuid::new_v4()),
        app_id: Set(app),
        build_id: Set(build),
        name: Set(name.into()),
        manifest_json: Set(Some(entry)),
        artifact_key: Set(format!("customer-apps/{app}/functions/{name}.js")),
        created_at: Set(chrono::Utc::now().into()),
    }
    .insert(db)
    .await
    .expect("seed function");
}

/// One seeded app, its workspace, and hosts that run its `seal` function.
struct Fixture {
    db: DatabaseConnection,
    app: apps::Model,
    ws: Workspace,
}

impl Fixture {
    async fn new() -> Self {
        let db = fresh_db(Schema::All).await.0;
        let app_id = seed_app(&db).await;
        let app = apps::Entity::find_by_id(app_id)
            .one(&db)
            .await
            .expect("read app")
            .expect("the app");
        let ws = workspace(&duck("w")).await;
        Self { db, app, ws }
    }

    /// Staging serves a build with `seal`, a task-marked `run-pipeline` and
    /// an unmarked `plain`; production serves an older one, whose
    /// `run-pipeline` has not opted in yet.
    async fn staged_and_older_production() -> Self {
        let fx = Self::new().await;
        let (db, app_id) = (&fx.db, fx.app.id);
        let build = seed_build(db, app_id, "b1").await;
        seed_function(db, app_id, build, "seal", json!({ "route": true })).await;
        seed_function(db, app_id, build, "run-pipeline", json!({ "task": true })).await;
        seed_function(db, app_id, build, "plain", json!({ "route": true })).await;
        set_pointer(db, app_id, &AppEnvironment::Staging, Some(build)).await;
        let older = seed_build(db, app_id, "b0").await;
        seed_function(db, app_id, older, "run-pipeline", json!({ "route": true })).await;
        set_pointer(db, app_id, &AppEnvironment::Production, Some(older)).await;
        fx
    }

    fn host(
        &self,
        policy: EnvPolicy,
        invocation_id: Uuid,
        read_only: bool,
    ) -> Arc<dyn FunctionHost> {
        self.host_of(policy, invocation_id, read_only, ("seal", "route"))
    }

    /// A host running `function` in invocation `mode`.
    fn host_of(
        &self,
        policy: EnvPolicy,
        invocation_id: Uuid,
        read_only: bool,
        (function, mode): (&str, &str),
    ) -> Arc<dyn FunctionHost> {
        let app = &self.app;
        into_arc(ProjectFunctionHost::new(
            self.ws.ctx(),
            crate::query_executor(),
            (self.db.clone(), crate::host_ports()),
            Vec::new(),
            app.project_id,
            app.id,
            app.org_id,
            Uuid::nil(),
            app.name.clone(),
            FunctionCapabilities {
                read_only,
                ..Default::default()
            },
            Default::default(),
            Reach::nowhere(),
            InvocationIdentity {
                invocation_id,
                function_name: function.into(),
                mode: mode.into(),
                request_id: None,
                app_slug: app.slug.clone(),
                user_id: None,
                user_email: None,
                credential_token_id: None,
            },
            policy,
        ))
    }

    /// How many tasks of this app are on the queue.
    async fn tasks_on_queue(&self) -> i64 {
        self.db
            .query_one_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT count(*)::bigint AS n FROM agentic_task_queue WHERE spec->'payload'->>'app_id' = $1",
                [self.app.id.to_string().into()],
            ))
            .await
            .expect("count")
            .expect("a row")
            .try_get("", "n")
            .expect("n")
    }
}

/// The queued task's spec payload and status.
async fn queued(db: &DatabaseConnection, task_id: &str) -> (Value, String) {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT spec, queue_status FROM agentic_task_queue WHERE task_id = $1",
            [task_id.into()],
        ))
        .await
        .expect("read the queue")
        .expect("the task is queued");
    let spec: Value = row.try_get("", "spec").expect("spec");
    let status: String = row.try_get("", "queue_status").expect("status");
    (spec["payload"].clone(), status)
}

async fn refusal(host: &Arc<dyn FunctionHost>, payload: Value) -> String {
    host.tasks_enqueue(payload)
        .await
        .expect_err("refused")
        .message
}

/// The first enqueue of a key: a `task`-trigger run of `run-pipeline` in the
/// caller's environment, carrying its wake and no body. Its task id.
async fn first_enqueue_is_queued(
    fx: &Fixture,
    staged: &Arc<dyn FunctionHost>,
    invocation: Uuid,
) -> String {
    let first = staged
        .tasks_enqueue(
            json!({ "function": "run-pipeline", "key": "wake:2026-12-18", "ref": "2026-12-18" }),
        )
        .await
        .expect("a task-marked function is queued");
    assert_eq!(first["deduped"], false, "{first}");
    let task_id = first["taskId"].as_str().expect("a task id").to_string();

    let (payload, status) = queued(&fx.db, &task_id).await;
    assert_eq!(status, "queued");
    assert_eq!(payload["app_id"], fx.app.id.to_string());
    assert_eq!(payload["function_name"], "run-pipeline");
    assert_eq!(payload["trigger"], "task");
    assert_eq!(
        payload["environment"], "staging",
        "the caller's environment"
    );
    assert!(
        payload.get("input").is_none_or(Value::is_null),
        "no body: {payload}"
    );
    assert_eq!(
        payload["wake"],
        json!({
            "key": "wake:2026-12-18",
            "ref": "2026-12-18",
            "enqueued_by_function": "seal",
            "enqueued_by_invocation": invocation.to_string(),
        })
    );
    task_id
}

/// Refusals, each before anything is queued: a target the build does not
/// mark, one it lacks, one marked only in another environment's build, and
/// any target from a read-only host.
async fn refusals_queue_nothing(fx: &Fixture, staged: &Arc<dyn FunctionHost>) {
    let not_marked = refusal(staged, json!({ "function": "plain", "key": "k" })).await;
    assert!(
        not_marked.starts_with("TaskRefused: ") && not_marked.contains("\"task\": true"),
        "{not_marked}"
    );
    let missing = refusal(staged, json!({ "function": "nope", "key": "k" })).await;
    assert!(
        missing.starts_with("TaskRefused: ") && missing.contains("no function `nope`"),
        "{missing}"
    );
    let not_in_production = refusal(
        &fx.host(production(&[]), Uuid::new_v4(), false),
        json!({ "function": "run-pipeline", "key": "k" }),
    )
    .await;
    assert!(
        not_in_production.starts_with("TaskRefused: ")
            && not_in_production.contains(
                "not marked `\"task\": true` in the build the production environment serves"
            ),
        "the opt-in is the build's, environment by environment: {not_in_production}"
    );
    let read_only = refusal(
        &fx.host(staging(&[]), Uuid::new_v4(), true),
        json!({ "function": "run-pipeline", "key": "k2" }),
    )
    .await;
    assert!(read_only.starts_with("TaskRefused: "), "{read_only}");
}

#[tokio::test]
async fn an_enqueue_queues_a_task_run_in_the_callers_environment_and_a_live_key_dedupes() {
    let fx = Fixture::staged_and_older_production().await;
    let invocation = Uuid::new_v4();
    let staged = fx.host(staging(&[]), invocation, false);
    let task_id = first_enqueue_is_queued(&fx, &staged, invocation).await;

    // The same key while the first is live joins it, from another run too.
    let again = fx
        .host(staging(&[]), Uuid::new_v4(), false)
        .tasks_enqueue(json!({ "function": "run-pipeline", "key": "wake:2026-12-18" }))
        .await
        .expect("a live key joins");
    assert_eq!(
        again,
        json!({ "taskId": task_id, "deduped": true, "delaySeconds": 0 })
    );

    // Another key is another task.
    let other = staged
        .tasks_enqueue(
            json!({ "function": "run-pipeline", "key": "wake:2026-12-19", "delaySeconds": 60 }),
        )
        .await
        .expect("another key");
    assert_eq!(other["deduped"], false);
    assert_eq!(other["delaySeconds"], 60, "a route's delay is its own");
    assert_ne!(other["taskId"], task_id.as_str());

    refusals_queue_nothing(&fx, &staged).await;
    assert_eq!(
        fx.tasks_on_queue().await,
        2,
        "two keys, two tasks; nothing refused was queued"
    );
}

/// Production serves one build whose `run-pipeline` declares `"task": true`.
async fn production_with_a_task_function() -> Fixture {
    let fx = Fixture::new().await;
    let build = seed_build(&fx.db, fx.app.id, "b1").await;
    seed_function(
        &fx.db,
        fx.app.id,
        build,
        "run-pipeline",
        json!({ "task": true }),
    )
    .await;
    set_pointer(&fx.db, fx.app.id, &AppEnvironment::Production, Some(build)).await;
    fx
}

/// The ninth enqueue of one invocation is refused, the eighth not. A join
/// counts: the keys repeat.
#[tokio::test]
async fn an_invocation_queues_at_most_eight() {
    assert_eq!(MAX_TASK_ENQUEUES_PER_INVOCATION, 8);
    let fx = production_with_a_task_function().await;
    let run = fx.host(production(&[]), Uuid::new_v4(), false);
    for i in 0..MAX_TASK_ENQUEUES_PER_INVOCATION {
        run.tasks_enqueue(json!({ "function": "run-pipeline", "key": format!("k{}", i % 4) }))
            .await
            .unwrap_or_else(|e| panic!("enqueue {i}: {}", e.message));
    }
    let over = refusal(&run, json!({ "function": "run-pipeline", "key": "k0" })).await;
    assert!(
        over.starts_with("TaskEnqueueLimit: ") && over.contains("8-enqueue limit"),
        "{over}"
    );
    assert_eq!(fx.tasks_on_queue().await, 4);
}

/// The app's environment holds at most `MAX_LIVE_TASKS` live tasks, from any
/// number of runs: one more key is `TaskQueueFull` and queues nothing; a held
/// key still joins.
#[tokio::test]
async fn an_environment_holds_at_most_sixteen_live_tasks() {
    assert_eq!(MAX_LIVE_TASKS, 16);
    let fx = production_with_a_task_function().await;
    for i in 0..MAX_LIVE_TASKS {
        fx.host(production(&[]), Uuid::new_v4(), false)
            .tasks_enqueue(json!({ "function": "run-pipeline", "key": format!("k{i}") }))
            .await
            .unwrap_or_else(|e| panic!("enqueue {i}: {}", e.message));
    }
    let run = fx.host(production(&[]), Uuid::new_v4(), false);
    let full = refusal(&run, json!({ "function": "run-pipeline", "key": "k16" })).await;
    assert!(
        full.starts_with(
            "TaskQueueFull: this app already has 16 live tasks in the production environment"
        ),
        "{full}"
    );
    let held = run
        .tasks_enqueue(json!({ "function": "run-pipeline", "key": "k3" }))
        .await
        .expect("a held key joins past the cap");
    assert_eq!(held["deduped"], true);
    assert_eq!(fx.tasks_on_queue().await, 16);
}

/// When the task becomes claimable, in seconds from now.
async fn starts_in(db: &DatabaseConnection, task_id: &str) -> i64 {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT EXTRACT(EPOCH FROM (available_at - now()))::bigint AS s \
             FROM agentic_task_queue WHERE task_id = $1",
            [task_id.into()],
        ))
        .await
        .expect("read the queue")
        .expect("the task is queued");
    row.try_get("", "s").expect("s")
}

/// A task's run queueing a task with no delay waits the floor, whether it
/// names its own function or another; the same enqueue from a route does not.
#[tokio::test]
async fn a_task_runs_enqueue_waits_five_seconds() {
    let fx = production_with_a_task_function().await;
    let looping = fx
        .host_of(
            production(&[]),
            Uuid::new_v4(),
            false,
            ("run-pipeline", "task"),
        )
        .tasks_enqueue(json!({ "function": "run-pipeline", "key": "again" }))
        .await
        .expect("a self-enqueue is queued, later");
    assert_eq!(looping["delaySeconds"], MIN_TASK_RUN_ENQUEUE_DELAY_SECS);
    let id = looping["taskId"].as_str().expect("a task id");
    let ahead = starts_in(&fx.db, id).await;
    assert!((3..=5).contains(&ahead), "starts in {ahead}s");

    // A task's run of `seal` naming `run-pipeline`: the floor holds too, so
    // two functions queueing each other do not loop either.
    let other = fx
        .host_of(production(&[]), Uuid::new_v4(), false, ("seal", "task"))
        .tasks_enqueue(json!({ "function": "run-pipeline", "key": "other", "delaySeconds": 2 }))
        .await
        .expect("another target, later");
    assert_eq!(other["delaySeconds"], MIN_TASK_RUN_ENQUEUE_DELAY_SECS);
    let longer = fx
        .host_of(production(&[]), Uuid::new_v4(), false, ("seal", "task"))
        .tasks_enqueue(json!({ "function": "run-pipeline", "key": "later", "delaySeconds": 60 }))
        .await
        .expect("a longer delay");
    assert_eq!(longer["delaySeconds"], 60, "a longer delay stands");

    let route = fx
        .host_of(
            production(&[]),
            Uuid::new_v4(),
            false,
            ("run-pipeline", "route"),
        )
        .tasks_enqueue(json!({ "function": "run-pipeline", "key": "now" }))
        .await
        .expect("a route's enqueue");
    assert_eq!(route["delaySeconds"], 0);
    let id = route["taskId"].as_str().expect("a task id");
    assert!(starts_in(&fx.db, id).await <= 0, "claimable now");
}

/// Whether the run selections would start `run_id` now: the latency worker's
/// selection, over the app's workspace.
async fn selectable(fx: &Fixture, run_id: &str) -> bool {
    oxy_airconductor::crud::find_pending_global_runs(&fx.db, Some(fx.app.project_id))
        .await
        .expect("select pending runs")
        .iter()
        .any(|r| r.run_id == run_id)
}

/// `ctx.tasks.hold` through the real host (`host/tasks_hold_op.rs`): the
/// caller's environment is held, so its queued task is not selected, while
/// another environment of the app is not held; `held` answers from any run of
/// the environment; a read-only host may read the hold but not change it; a
/// renewal keeps `since`; `release` makes the task selectable again.
#[tokio::test]
async fn a_hold_keeps_the_environments_queued_tasks_until_it_is_released() {
    let fx = Fixture::staged_and_older_production().await;
    let staged = fx.host(staging(&[]), Uuid::new_v4(), false);

    let held = staged
        .tasks_hold(
            "hold".into(),
            json!({ "reason": "budget", "forSeconds": 3600 }),
        )
        .await
        .expect("the app holds its own environment");
    assert_eq!(held["held"], true, "{held}");
    assert_eq!(held["reason"], "budget");
    assert!(held["until"].is_string(), "{held}");

    let enqueued = staged
        .tasks_enqueue(json!({ "function": "run-pipeline", "key": "wake:held" }))
        .await
        .expect("a task queues while held");
    let run_id = enqueued["taskId"].as_str().expect("a task id").to_string();
    assert!(!selectable(&fx, &run_id).await, "held: not selected");

    let other_run = fx.host(staging(&[]), Uuid::new_v4(), true);
    let read = other_run
        .tasks_hold("held".into(), json!({}))
        .await
        .expect("a read-only function reads the hold");
    assert_eq!(read["since"], held["since"], "{read}");
    let refused = other_run
        .tasks_hold("release".into(), json!({}))
        .await
        .expect_err("a read-only function cannot release");
    assert!(
        refused.message.starts_with("TaskRefused: "),
        "{}",
        refused.message
    );

    let production = fx.host(production(&[]), Uuid::new_v4(), false);
    assert_eq!(
        production
            .tasks_hold("held".into(), json!({}))
            .await
            .unwrap(),
        json!({ "held": false }),
        "another environment of the app is not held"
    );

    let renewed = staged
        .tasks_hold("hold".into(), json!({ "reason": "still over" }))
        .await
        .expect("renew");
    assert_eq!(renewed["since"], held["since"], "a renewal keeps its start");
    assert!(renewed.get("until").is_none(), "no end now: {renewed}");

    let bad = staged
        .tasks_hold("hold".into(), json!({ "forSeconds": 30 }))
        .await
        .expect_err("under a minute");
    assert!(
        bad.message.starts_with("TaskBadRequest: "),
        "{}",
        bad.message
    );

    assert_eq!(
        staged
            .tasks_hold("release".into(), json!({}))
            .await
            .unwrap(),
        json!({ "released": true })
    );
    assert!(selectable(&fx, &run_id).await, "released: selected again");
    assert_eq!(
        staged
            .tasks_hold("release".into(), json!({}))
            .await
            .unwrap(),
        json!({ "released": false })
    );
}

/// Production's hold names the scope production's runs carry (the writers
/// stamp `production` when a task names no environment): a task queued from
/// a held production waits, and starts once released.
#[tokio::test]
async fn a_production_hold_keeps_productions_queued_task() {
    let fx = production_with_a_task_function().await;
    let prod = fx.host_of(
        production(&[]),
        Uuid::new_v4(),
        false,
        ("run-pipeline", "task"),
    );
    prod.tasks_hold("hold".into(), json!(null))
        .await
        .expect("production holds itself");
    let enqueued = prod
        .tasks_enqueue(json!({ "function": "run-pipeline", "key": "wake:prod" }))
        .await
        .expect("a task queues while held");
    let run_id = enqueued["taskId"].as_str().expect("a task id").to_string();
    assert!(!selectable(&fx, &run_id).await, "held: not selected");
    assert_eq!(
        prod.tasks_hold("release".into(), json!({})).await.unwrap(),
        json!({ "released": true })
    );
    assert!(selectable(&fx, &run_id).await, "released: selected again");
}
