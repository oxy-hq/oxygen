//! `/admin/internal-jobs/*` — the task queue. A queue row has no org column; its
//! tenant is the org of the workspace its run belongs to, and its payload is that
//! tenant's.

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use axum::Extension;
use axum::extract::{OriginalUri, Path, Query};
use axum::http::StatusCode;
use oxy_api_admin::internal_jobs::{
    DeadLetterQuery, LaneLimitBody, LatencyQuery, LimitQuery, PauseBody, TasksQuery, cancel_task,
    create_pause, delete_dead, delete_pause, discard_org_held, get_task, latency, list_dead_letter,
    list_lanes, list_pauses, list_tasks, list_workers, put_lane_limit, queue_stats,
    recent_failures, reenqueue_dead, run_reaper, run_retention,
};
use oxy_authz::AuthenticatedUser;
use oxy_surface_core::audit::RequestActor;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, FromQueryResult, Statement};
use uuid::Uuid;

use super::fixture::{World, reply, scope_of, world};

/// The audit actor of a staff session: what the router's extractor hands the writes.
pub(super) fn staff(user: &AuthenticatedUser) -> RequestActor {
    RequestActor::session(user.clone())
}

/// The URI the tasks list builds its `Link` from.
fn tasks_uri() -> OriginalUri {
    OriginalUri("/api/admin/internal-jobs/tasks".parse().unwrap())
}

/// The URI the dead-letter list builds its `Link` from, as the router hands it.
fn dead_letter_uri() -> OriginalUri {
    OriginalUri("/api/admin/internal-jobs/dead-letter".parse().unwrap())
}

/// A task on the queue in `status`, belonging (through its run) to `workspace`.
pub(super) async fn task(
    db: &DatabaseConnection,
    workspace: Uuid,
    status: &str,
    worker: Option<&str>,
) -> String {
    let id = format!("task-{}", Uuid::new_v4());
    agentic_runtime::crud::runs::insert_run(
        db,
        &id,
        "compile main",
        None,
        "compile",
        None,
        workspace,
    )
    .await
    .expect("seed run");
    let spec = TaskSpec::Compile {
        workspace_id: workspace,
        git_sha: None,
        branch: None,
        promote: false,
        kind: Some("main".to_string()),
        owner_user_id: None,
        from_git: false,
    };
    oxy_airconductor::crud::queue::enqueue_task(db, &id, &id, None, &spec, None, TaskScope::Global)
        .await
        .expect("enqueue task");
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue \
         SET queue_status = $2, worker_id = $3, \
             claimed_at = CASE WHEN $3::text IS NULL THEN NULL ELSE now() END, \
             updated_at = now() \
         WHERE task_id = $1",
        [
            id.clone().into(),
            status.into(),
            worker.map(str::to_string).into(),
        ],
    ))
    .await
    .expect("set task status");
    id
}

#[derive(FromQueryResult)]
struct StatusRow {
    queue_status: String,
}

async fn status_of(db: &DatabaseConnection, task_id: &str) -> Option<String> {
    StatusRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT queue_status FROM agentic_task_queue WHERE task_id = $1",
        [task_id.into()],
    ))
    .one(db)
    .await
    .expect("read task status")
    .map(|r| r.queue_status)
}

struct Dead {
    a: String,
    b: String,
    /// Its run's workspace belongs to no org.
    orphan: String,
    /// Its run names a workspace that does not exist — a system job.
    system: String,
}

/// One dead task per owner. Org A's is the OLDEST, so a listing that pages before it
/// narrows shows the bounded caller someone else's row first.
async fn seed_dead(w: &World) -> Dead {
    Dead {
        a: task(&w.db, w.ws_a, "dead", None).await,
        b: task(&w.db, w.ws_b, "dead", None).await,
        orphan: task(&w.db, w.ws_orphan, "dead", None).await,
        system: task(&w.db, Uuid::new_v4(), "dead", None).await,
    }
}

/// The finding, on internal jobs: task payloads, run errors and the originating
/// user of every tenant's failed work.
#[tokio::test]
async fn a_bounded_grant_lists_only_its_own_orgs_failed_and_dead_tasks() {
    let w = world().await;
    let dead = seed_dead(&w).await;

    let failures = reply(
        recent_failures(
            scope_of(&w.db, &w.bounded).await,
            Query(LimitQuery::default()),
        )
        .await,
    )
    .await;
    assert_eq!(failures.status, StatusCode::OK);
    assert_eq!(
        failures.column(None, "task_id"),
        vec![dead.a.clone()],
        "another tenant's (or a platform-level) failed task leaked"
    );
    assert!(
        !failures.body.to_string().contains(&w.ws_b.to_string()),
        "org B's task payload reached a grant bounded to org A"
    );

    let letters = reply(
        list_dead_letter(
            scope_of(&w.db, &w.bounded).await,
            dead_letter_uri(),
            Query(DeadLetterQuery::default()),
        )
        .await,
    )
    .await;
    assert_eq!(letters.column(None, "task_id"), vec![dead.a.clone()]);
    assert_eq!(
        letters.total,
        Some(1),
        "the dead-letter total counted other tenants' tasks"
    );
    assert!(!letters.has_next(), "one dead task is one page");

    // In the query, ahead of LIMIT: org A's task is the oldest of the four.
    let first = reply(
        list_dead_letter(
            scope_of(&w.db, &w.bounded).await,
            dead_letter_uri(),
            Query(DeadLetterQuery {
                limit: Some(1),
                offset: None,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(
        first.column(None, "task_id"),
        vec![dead.a.clone()],
        "a page of one must be org A's task, not the newest task on the queue"
    );
}

/// Counts leak too: the queue depth and the fleet's in-flight load are every
/// tenant's volume.
#[tokio::test]
async fn a_bounded_grants_queue_stats_and_workers_count_only_its_own_orgs_tasks() {
    let w = world().await;
    task(&w.db, w.ws_a, "claimed", Some("worker-a")).await;
    task(&w.db, w.ws_b, "claimed", Some("worker-b")).await;
    task(&w.db, w.ws_b, "dead", None).await;
    task(&w.db, w.ws_orphan, "failed", None).await;

    let stats = reply(queue_stats(scope_of(&w.db, &w.bounded).await).await).await;
    assert_eq!(stats.status, StatusCode::OK);
    assert_eq!(stats.body["total"]["claimed"], 1, "{}", stats.body);
    assert_eq!(stats.body["total"]["dead"], 0, "{}", stats.body);
    assert_eq!(stats.body["total"]["failed"], 0, "{}", stats.body);

    let workers = reply(list_workers(scope_of(&w.db, &w.bounded).await).await).await;
    assert_eq!(
        workers.column(Some("workers"), "worker_id"),
        vec!["worker-a".to_string()],
        "a worker that only ever touched org B's tasks is listed"
    );
    assert_eq!(workers.body["workers"][0]["inflight_count"], 1);

    for (who, actor) in w.everything_readers() {
        let stats = reply(queue_stats(scope_of(&w.db, actor).await).await).await;
        assert_eq!(stats.body["total"]["claimed"], 2, "{who}");
        assert_eq!(stats.body["total"]["dead"], 1, "{who}");
        assert_eq!(stats.body["total"]["failed"], 1, "{who}");
        let workers = reply(list_workers(scope_of(&w.db, actor).await).await).await;
        assert_eq!(
            workers.column(Some("workers"), "worker_id").len(),
            2,
            "{who}"
        );
    }
}

/// By id: out of scope is **not found** — the same answer, status and body, a task
/// id that does not exist gets — and nothing is written.
#[tokio::test]
async fn a_bounded_grant_cannot_reenqueue_or_delete_another_orgs_dead_task() {
    let w = world().await;
    let dead = seed_dead(&w).await;

    let missing = reply(
        reenqueue_dead(
            scope_of(&w.db, &w.bounded).await,
            staff(&w.bounded),
            Path("task-does-not-exist".into()),
        )
        .await,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    for id in [&dead.b, &dead.orphan, &dead.system] {
        let revived = reply(
            reenqueue_dead(
                scope_of(&w.db, &w.bounded).await,
                staff(&w.bounded),
                Path(id.clone()),
            )
            .await,
        )
        .await;
        assert_eq!(revived.status, StatusCode::NOT_FOUND, "re-enqueued {id}");
        assert_eq!(
            revived.body, missing.body,
            "an out-of-scope task must be indistinguishable from a missing one"
        );
        let deleted = reply(
            delete_dead(
                scope_of(&w.db, &w.bounded).await,
                staff(&w.bounded),
                Path(id.clone()),
            )
            .await,
        )
        .await;
        assert_eq!(deleted.status, StatusCode::NOT_FOUND, "deleted {id}");
        assert_eq!(
            status_of(&w.db, id).await.as_deref(),
            Some("dead"),
            "task {id} was written to by a grant that does not reach it"
        );
    }

    // Its own org's task is still its to act on.
    let revived = reply(
        reenqueue_dead(
            scope_of(&w.db, &w.bounded).await,
            staff(&w.bounded),
            Path(dead.a.clone()),
        )
        .await,
    )
    .await;
    assert_eq!(revived.status, StatusCode::OK, "{}", revived.body);
    assert_eq!(status_of(&w.db, &dead.a).await.as_deref(), Some("queued"));
}

/// A fleet-wide action reaches every tenant at once, so it is platform-level.
#[tokio::test]
async fn a_bounded_grant_cannot_run_the_fleet_wide_reaper_or_retention_sweep() {
    let w = world().await;

    let reaper = reply(
        run_reaper(
            axum::extract::State(agentic_runtime::state::RunObservers::none()),
            scope_of(&w.db, &w.bounded).await,
            staff(&w.bounded),
        )
        .await,
    )
    .await;
    assert_eq!(reaper.status, StatusCode::NOT_FOUND);
    let retention =
        reply(run_retention(scope_of(&w.db, &w.bounded).await, staff(&w.bounded)).await).await;
    assert_eq!(retention.status, StatusCode::NOT_FOUND);

    for (who, actor) in w.everything_readers() {
        assert_eq!(
            reply(
                run_reaper(
                    axum::extract::State(agentic_runtime::state::RunObservers::none()),
                    scope_of(&w.db, actor).await,
                    staff(actor)
                )
                .await
            )
            .await
            .status,
            StatusCode::OK,
            "{who}"
        );
        assert_eq!(
            reply(run_retention(scope_of(&w.db, actor).await, staff(actor)).await)
                .await
                .status,
            StatusCode::OK,
            "{who}"
        );
    }
}

/// Control: unbounded staff see and act on every tenant's tasks and the
/// platform-level ones, exactly as before.
#[tokio::test]
async fn unbounded_staff_see_and_act_on_every_task_including_platform_level() {
    let w = world().await;
    let dead = seed_dead(&w).await;
    let all = [&dead.a, &dead.b, &dead.orphan, &dead.system];

    for (who, actor) in w.everything_readers() {
        let failures = reply(
            recent_failures(scope_of(&w.db, actor).await, Query(LimitQuery::default())).await,
        )
        .await;
        let ids = failures.column(None, "task_id");
        for id in all {
            assert!(ids.contains(id), "{who} no longer lists task {id}");
        }
        let letters = reply(
            list_dead_letter(
                scope_of(&w.db, actor).await,
                dead_letter_uri(),
                Query(DeadLetterQuery::default()),
            )
            .await,
        )
        .await;
        assert_eq!(letters.total, Some(4), "{who}");
        assert_eq!(letters.column(None, "task_id").len(), 4, "{who}");
    }

    // Three of the four: the link offers the fourth, at the next offset.
    let page = reply(
        list_dead_letter(
            scope_of(&w.db, &w.unbounded).await,
            dead_letter_uri(),
            Query(DeadLetterQuery {
                limit: Some(3),
                offset: None,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(page.column(None, "task_id").len(), 3);
    assert!(
        page.has_next() && page.link.contains("offset=3"),
        "{}",
        page.link
    );

    let revived = reply(
        reenqueue_dead(
            scope_of(&w.db, &w.unbounded).await,
            staff(&w.unbounded),
            Path(dead.b.clone()),
        )
        .await,
    )
    .await;
    assert_eq!(revived.status, StatusCode::OK, "{}", revived.body);
    let deleted = reply(
        delete_dead(
            scope_of(&w.db, &w.owner).await,
            staff(&w.owner),
            Path(dead.system.clone()),
        )
        .await,
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(status_of(&w.db, &dead.system).await, None);
}

// The task browser, the debug panel, cancel, pauses, latency and the worker registry.

#[derive(FromQueryResult)]
struct CountRow {
    cnt: i64,
}

/// How many audit rows carry `action`.
async fn audit_count(db: &DatabaseConnection, action: &str) -> i64 {
    CountRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) AS cnt FROM audit_events WHERE action = $1",
        [action.into()],
    ))
    .one(db)
    .await
    .expect("count audit rows")
    .map(|r| r.cnt)
    .unwrap_or(0)
}

#[derive(FromQueryResult)]
struct CancelFlagRow {
    flagged: bool,
}

/// Whether a cancel has been requested on the run.
async fn cancel_requested(db: &DatabaseConnection, run_id: &str) -> bool {
    CancelFlagRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT cancel_requested_at IS NOT NULL AS flagged FROM agentic_runs WHERE id = $1",
        [run_id.into()],
    ))
    .one(db)
    .await
    .expect("read cancel flag")
    .map(|r| r.flagged)
    .unwrap_or(false)
}

pub(super) fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

pub(super) async fn list(
    w: &World,
    user: &AuthenticatedUser,
    q: TasksQuery,
) -> super::fixture::Reply {
    reply(list_tasks(scope_of(&w.db, user).await, tasks_uri(), Query(q)).await).await
}

pub(super) fn only_status(status: &str) -> TasksQuery {
    TasksQuery {
        status: Some(status.into()),
        ..Default::default()
    }
}

/// One task per owner and state: two of org A's, one of org B's, an org-less one and
/// a system job.
struct Mix {
    a_queued: String,
    a_failed: String,
    b_queued: String,
    orphan: String,
    system: String,
}

async fn seed_mix(w: &World) -> Mix {
    Mix {
        a_queued: task(&w.db, w.ws_a, "queued", None).await,
        a_failed: task(&w.db, w.ws_a, "failed", None).await,
        b_queued: task(&w.db, w.ws_b, "queued", None).await,
        orphan: task(&w.db, w.ws_orphan, "failed", None).await,
        system: task(&w.db, Uuid::new_v4(), "dead", None).await,
    }
}

#[tokio::test]
async fn a_bounded_grants_task_list_and_its_total_cover_only_its_own_orgs() {
    let w = world().await;
    let m = seed_mix(&w).await;
    let extra = task(&w.db, w.ws_a, "queued", None).await;

    // No status is the live class: org A's two queued tasks, none of the others.
    let own = list(&w, &w.bounded, TasksQuery::default()).await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    assert_eq!(
        sorted(own.column(None, "task_id")),
        sorted(vec![m.a_queued.clone(), extra.clone()]),
        "another tenant's, an org-less or a system task leaked"
    );
    assert_eq!(own.total, Some(2), "the total counted other tenants' tasks");

    let finished = list(&w, &w.bounded, only_status("failed,dead")).await;
    assert_eq!(finished.column(None, "task_id"), vec![m.a_failed.clone()]);
    assert_eq!(finished.total, Some(1));

    // The page is narrowed ahead of LIMIT, and the next link follows the narrowed rows.
    let first = list(
        &w,
        &w.bounded,
        TasksQuery {
            limit: Some(1),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(first.column(None, "task_id").len(), 1);
    assert_eq!(first.total, Some(2));
    assert!(
        first.has_next() && first.link.contains("after_id="),
        "{}",
        first.link
    );

    // Another org's filter narrows further, it never widens.
    let other = list(
        &w,
        &w.bounded,
        TasksQuery {
            org: Some(w.org_b.to_string()),
            ..Default::default()
        },
    )
    .await;
    assert!(other.column(None, "task_id").is_empty());
    assert_eq!(other.total, Some(0));

    for (who, actor) in w.everything_readers() {
        let live = list(&w, actor, TasksQuery::default()).await;
        assert_eq!(live.total, Some(3), "{who}");
        let done = list(&w, actor, only_status("completed,failed,cancelled,dead")).await;
        assert_eq!(done.total, Some(3), "{who}");
        let b = list(
            &w,
            actor,
            TasksQuery {
                org: Some(w.org_b.to_string()),
                ..Default::default()
            },
        )
        .await;
        assert_eq!(b.column(None, "task_id"), vec![m.b_queued.clone()], "{who}");
    }
}

#[tokio::test]
async fn the_task_list_filters_by_status_kind_worker_and_text() {
    let w = world().await;
    let m = seed_mix(&w).await;
    let claimed = task(&w.db, w.ws_a, "claimed", Some("worker-x")).await;

    let failed = list(&w, &w.unbounded, only_status("failed")).await;
    assert_eq!(
        sorted(failed.column(None, "task_id")),
        sorted(vec![m.a_failed.clone(), m.orphan.clone()])
    );
    let two = list(&w, &w.unbounded, only_status("dead,failed")).await;
    assert_eq!(two.total, Some(3), "{}", two.body);
    let mixed = list(&w, &w.unbounded, only_status("dead,queued")).await;
    assert_eq!(mixed.status, StatusCode::BAD_REQUEST);
    assert_eq!(mixed.body["code"], "mixed_statuses", "{}", mixed.body);

    let bad = list(&w, &w.unbounded, only_status("running")).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.body["code"], "invalid_status");

    let kind = |k: &str| TasksQuery {
        kind: Some(k.into()),
        ..Default::default()
    };
    // The live class: both queued tasks and the claimed one.
    assert_eq!(list(&w, &w.unbounded, kind("compile")).await.total, Some(3));
    assert_eq!(list(&w, &w.unbounded, kind("agent")).await.total, Some(0));

    let by_worker = list(
        &w,
        &w.unbounded,
        TasksQuery {
            worker: Some("worker-x".into()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(by_worker.column(None, "task_id"), vec![claimed.clone()]);

    // Substring, case-insensitive, over the task id.
    let needle = claimed[claimed.len() - 12..].to_uppercase();
    let by_text = list(
        &w,
        &w.unbounded,
        TasksQuery {
            q: Some(needle),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(by_text.column(None, "task_id"), vec![claimed]);

    // `%` is a character to find, not a wildcard.
    let wildcard = list(
        &w,
        &w.unbounded,
        TasksQuery {
            q: Some("%".into()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(wildcard.total, Some(0), "{}", wildcard.body);
}

#[tokio::test]
async fn a_queued_task_under_a_pause_reads_paused_in_the_list() {
    let w = world().await;
    let m = seed_mix(&w).await;

    let before = list(&w, &w.unbounded, only_status("queued")).await;
    assert!(
        before
            .body
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["paused"] == false),
        "{}",
        before.body
    );

    let made = reply(
        create_pause(
            scope_of(&w.db, &w.unbounded).await,
            staff(&w.unbounded),
            axum::Json(PauseBody {
                scope: "source_type".into(),
                target: Some("compile".into()),
                reason: "holding compiles".into(),
                expires_in_secs: None,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    assert_eq!(made.body["held_runs"], 2, "{}", made.body);

    let after = list(&w, &w.unbounded, TasksQuery::default()).await;
    assert_eq!(after.body.as_array().unwrap().len(), 2, "{}", after.body);
    for row in after.body.as_array().unwrap() {
        assert_eq!(row["paused"], true, "{row}");
    }
    let finished = list(&w, &w.unbounded, only_status("dead")).await;
    assert!(finished.column(None, "task_id").contains(&m.system));
}

#[tokio::test]
async fn a_task_outside_the_grant_is_not_found_by_id_and_cannot_be_cancelled() {
    let w = world().await;
    let m = seed_mix(&w).await;

    let missing = reply(
        get_task(
            scope_of(&w.db, &w.bounded).await,
            Path("task-does-not-exist".into()),
        )
        .await,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.body["code"], "task_not_found");

    for id in [&m.b_queued, &m.orphan, &m.system] {
        let read = reply(get_task(scope_of(&w.db, &w.bounded).await, Path(id.clone())).await).await;
        assert_eq!(read.status, StatusCode::NOT_FOUND, "read {id}");
        assert_eq!(read.body, missing.body, "{id} must look missing");
        let cancel = reply(
            cancel_task(
                scope_of(&w.db, &w.bounded).await,
                staff(&w.bounded),
                Path(id.clone()),
            )
            .await,
        )
        .await;
        assert_eq!(cancel.status, StatusCode::NOT_FOUND, "cancelled {id}");
        assert_eq!(cancel.body, missing.body);
        assert!(!cancel_requested(&w.db, id).await, "{id} was flagged");
    }
    assert_eq!(audit_count(&w.db, "queue.task.cancel_requested").await, 0);
}

#[tokio::test]
async fn the_debug_panel_returns_the_row_its_transitions_and_its_tree() {
    let w = world().await;
    let id = task(&w.db, w.ws_a, "claimed", Some("worker-a")).await;

    let read = reply(get_task(scope_of(&w.db, &w.bounded).await, Path(id.clone())).await).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    assert_eq!(read.body["task"]["task_id"], id.as_str());
    assert_eq!(read.body["task"]["root_task_id"], id.as_str());
    assert_eq!(read.body["task"]["queue_status"], "claimed");
    assert_eq!(read.body["task"]["paused"], false);
    assert_eq!(read.body["task"]["source_type"], "compile");

    let events: Vec<&str> = read.body["transitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["event"].as_str().unwrap())
        .collect();
    assert_eq!(events.first(), Some(&"enqueued"), "{}", read.body);
    assert_eq!(events.last(), Some(&"claimed"), "{}", read.body);

    let tree = read.body["tree"].as_array().unwrap();
    assert_eq!(tree.len(), 1, "{}", read.body);
    assert_eq!(tree[0]["task_id"], id.as_str());
    assert_eq!(tree[0]["task_type"], "compile");
}

#[tokio::test]
async fn cancel_flags_the_root_run_and_audits_it_and_refuses_a_task_that_is_not_live() {
    let w = world().await;
    let live = task(&w.db, w.ws_a, "queued", None).await;
    let done = task(&w.db, w.ws_a, "completed", None).await;

    let cancelled = reply(
        cancel_task(
            scope_of(&w.db, &w.bounded).await,
            staff(&w.bounded),
            Path(live.clone()),
        )
        .await,
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{}", cancelled.body);
    assert_eq!(cancelled.body["run_id"], live.as_str());
    // A queued root is live: its driver closes it, so nothing was closed here.
    assert_eq!(cancelled.body["closed"], false);
    assert!(cancel_requested(&w.db, &live).await);
    assert_eq!(audit_count(&w.db, "queue.task.cancel_requested").await, 1);

    let refused = reply(
        cancel_task(
            scope_of(&w.db, &w.unbounded).await,
            staff(&w.unbounded),
            Path(done.clone()),
        )
        .await,
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.body["code"], "not_live");
    assert!(!cancel_requested(&w.db, &done).await);
    assert_eq!(audit_count(&w.db, "queue.task.cancel_requested").await, 1);
}

#[tokio::test]
async fn a_bounded_grant_cannot_read_or_change_the_pauses() {
    let w = world().await;
    let body = || PauseBody {
        scope: "all".into(),
        target: None,
        reason: "incident".into(),
        expires_in_secs: None,
    };

    let read = reply(list_pauses(scope_of(&w.db, &w.bounded).await).await).await;
    assert_eq!(read.status, StatusCode::NOT_FOUND);
    let made = reply(
        create_pause(
            scope_of(&w.db, &w.bounded).await,
            staff(&w.bounded),
            axum::Json(body()),
        )
        .await,
    )
    .await;
    assert_eq!(made.status, StatusCode::NOT_FOUND);
    assert_eq!(audit_count(&w.db, "queue.paused").await, 0);

    // A real pause an unbounded grant made is not the bounded one's to lift either.
    let real = reply(
        create_pause(
            scope_of(&w.db, &w.unbounded).await,
            staff(&w.unbounded),
            axum::Json(body()),
        )
        .await,
    )
    .await;
    assert_eq!(real.status, StatusCode::OK, "{}", real.body);
    let id: Uuid = real.body["id"].as_str().unwrap().parse().unwrap();
    let lifted = reply(
        delete_pause(
            scope_of(&w.db, &w.bounded).await,
            staff(&w.bounded),
            Path(id),
        )
        .await,
    )
    .await;
    assert_eq!(lifted.status, StatusCode::NOT_FOUND);
    let still = reply(list_pauses(scope_of(&w.db, &w.unbounded).await).await).await;
    assert_eq!(still.body["pauses"].as_array().unwrap().len(), 1);
}

fn pause_body(
    scope: &str,
    target: Option<String>,
    reason: &str,
    expires: Option<u64>,
) -> PauseBody {
    PauseBody {
        scope: scope.into(),
        target,
        reason: reason.into(),
        expires_in_secs: expires,
    }
}

/// `body` created by `actor`, as the router would hand it.
async fn pause_as(w: &World, actor: &AuthenticatedUser, body: PauseBody) -> super::fixture::Reply {
    reply(create_pause(scope_of(&w.db, actor).await, staff(actor), axum::Json(body)).await).await
}

async fn lift_as(w: &World, actor: &AuthenticatedUser, id: Uuid) -> super::fixture::Reply {
    reply(delete_pause(scope_of(&w.db, actor).await, staff(actor), Path(id)).await).await
}

#[tokio::test]
async fn an_unbounded_grant_pauses_and_sees_what_is_held() {
    let w = world().await;
    task(&w.db, w.ws_a, "queued", None).await;
    task(&w.db, w.ws_b, "queued", None).await;
    task(&w.db, w.ws_b, "claimed", Some("worker-b")).await;

    let for_a = pause_as(
        &w,
        &w.unbounded,
        pause_body(
            "workspace",
            Some(w.ws_a.to_string()),
            "  org A is migrating  ",
            Some(3600),
        ),
    )
    .await;
    assert_eq!(for_a.status, StatusCode::OK, "{}", for_a.body);
    assert_eq!(for_a.body["scope"], "workspace");
    assert_eq!(for_a.body["target"], w.ws_a.to_string());
    assert_eq!(for_a.body["target_label"], "ws-a");
    assert_eq!(for_a.body["reason"], "org A is migrating");
    assert_eq!(for_a.body["paused_by"], "unbounded@staff-scope.test");
    assert_eq!(
        for_a.body["held_runs"], 1,
        "only A's queued root: {}",
        for_a.body
    );
    assert!(for_a.body["expires_at"].is_string());

    let everything = pause_as(&w, &w.owner, pause_body("all", None, "full stop", None)).await;
    assert_eq!(everything.status, StatusCode::OK, "{}", everything.body);
    assert_eq!(everything.body["held_runs"], 2, "{}", everything.body);

    let again = pause_as(
        &w,
        &w.unbounded,
        pause_body("all", None, "full stop again", None),
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.body["code"], "already_paused");

    // An app's hold, as the app writes it: listed apart, never among the pauses.
    let held_app = format!("{}/production", Uuid::new_v4());
    w.db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO agentic_queue_pauses (id, scope, target, reason, paused_by) \
         VALUES ($1, 'app', $2, 'budget spent', 'app')",
        [Uuid::new_v4().into(), held_app.clone().into()],
    ))
    .await
    .unwrap();

    // An operator's function pause, as the app console mirrors it: listed apart too.
    let paused_function = format!("{}/sync", Uuid::new_v4());
    w.db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO agentic_queue_pauses (id, scope, target, reason, paused_by) \
         VALUES ($1, 'app_function_schedule', $2, 'bad feed', 'ana@oxy.tech')",
        [Uuid::new_v4().into(), paused_function.clone().into()],
    ))
    .await
    .unwrap();

    let listed = reply(list_pauses(scope_of(&w.db, &w.unbounded).await).await).await;
    let pauses = listed.body["pauses"].as_array().unwrap();
    assert_eq!(pauses.len(), 2, "{}", listed.body);
    assert_eq!(pauses[0]["scope"], "all", "newest first");
    let app_holds = listed.body["app_holds"].as_array().unwrap();
    assert_eq!(app_holds.len(), 1, "{}", listed.body);
    assert_eq!(app_holds[0]["target"], held_app);
    assert_eq!(app_holds[0]["held_runs"], 0, "no run carries that app");
    let function_pauses = listed.body["function_pauses"].as_array().unwrap();
    assert_eq!(function_pauses.len(), 1, "{}", listed.body);
    assert_eq!(function_pauses[0]["scope"], "app_function_schedule");
    assert_eq!(function_pauses[0]["target"], paused_function);
    assert_eq!(
        function_pauses[0]["held_runs"], 0,
        "no run carries that app"
    );
    assert_eq!(audit_count(&w.db, "queue.paused").await, 2);
}

#[tokio::test]
async fn a_malformed_pause_is_refused_and_leaves_nothing() {
    let w = world().await;
    for (scope, target) in [
        ("galaxy", None),
        ("all", Some("x".to_string())),
        ("source_type", Some("Not Snake".to_string())),
        ("workspace", Some(Uuid::new_v4().to_string())),
        // An app's hold is the app's to write, not staff's.
        ("app", Some(format!("{}/production", Uuid::new_v4()))),
        // A function pause is set in the app's console, which mirrors it.
        ("app_function", Some(format!("{}/sync", Uuid::new_v4()))),
    ] {
        let bad = pause_as(
            &w,
            &w.unbounded,
            pause_body(scope, target.clone(), "a reason", None),
        )
        .await;
        assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{scope} {target:?}");
        assert_eq!(bad.body["code"], "invalid_pause");
    }
    let listed = reply(list_pauses(scope_of(&w.db, &w.unbounded).await).await).await;
    assert!(listed.body["pauses"].as_array().unwrap().is_empty());
    assert_eq!(audit_count(&w.db, "queue.paused").await, 0);
}

#[tokio::test]
async fn a_pause_is_lifted_once_and_the_resume_is_audited() {
    let w = world().await;
    let made = pause_as(
        &w,
        &w.unbounded,
        pause_body("workspace", Some(w.ws_a.to_string()), "org A", Some(3600)),
    )
    .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let id: Uuid = made.body["id"].as_str().unwrap().parse().unwrap();

    assert_eq!(
        lift_as(&w, &w.unbounded, id).await.status,
        StatusCode::NO_CONTENT
    );
    let gone = lift_as(&w, &w.unbounded, id).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    assert_eq!(gone.body["code"], "pause_not_found");
    assert_eq!(audit_count(&w.db, "queue.resumed").await, 1);
}

#[tokio::test]
async fn an_expired_pause_neither_lists_nor_blocks_a_new_one() {
    let w = world().await;
    w.db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO agentic_queue_pauses (id, scope, target, reason, paused_by, paused_at, expires_at) \
         VALUES ($1, 'all', '', 'old incident', 'someone', now() - interval '2 hours', \
                 now() - interval '1 hour')",
        [Uuid::new_v4().into()],
    ))
    .await
    .expect("seed an expired pause");

    let listed = reply(list_pauses(scope_of(&w.db, &w.unbounded).await).await).await;
    assert!(listed.body["pauses"].as_array().unwrap().is_empty());

    let made = reply(
        create_pause(
            scope_of(&w.db, &w.unbounded).await,
            staff(&w.unbounded),
            axum::Json(PauseBody {
                scope: "all".into(),
                target: None,
                reason: "new incident".into(),
                expires_in_secs: Some(600),
            }),
        )
        .await,
    )
    .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
}

// Lanes

fn lane_map() -> std::sync::Arc<agentic_core::lane::LaneMap> {
    std::sync::Arc::new(agentic_core::lane::LaneMap::new(&[
        ("heavy", &["airway"]),
        ("sandbox", &["isolation_agent"]),
    ]))
}

fn lane_body(max: Option<i64>, per_workspace: Option<i64>, reason: &str) -> LaneLimitBody {
    LaneLimitBody {
        max_in_flight: max,
        max_in_flight_per_workspace: per_workspace,
        reason: reason.into(),
    }
}

async fn lanes_as(w: &World, actor: &AuthenticatedUser) -> super::fixture::Reply {
    reply(list_lanes(scope_of(&w.db, actor).await, Extension(lane_map())).await).await
}

async fn limit_as(
    w: &World,
    actor: &AuthenticatedUser,
    lane: &str,
    body: LaneLimitBody,
) -> super::fixture::Reply {
    reply(
        put_lane_limit(
            scope_of(&w.db, actor).await,
            staff(actor),
            Extension(lane_map()),
            Path(lane.to_string()),
            axum::Json(body),
        )
        .await,
    )
    .await
}

fn lane_row<'a>(body: &'a serde_json::Value, lane: &str) -> &'a serde_json::Value {
    body["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["lane"] == lane)
        .unwrap_or_else(|| panic!("no lane {lane} in {body}"))
}

#[tokio::test]
async fn an_empty_queue_lists_every_lane_at_zero_with_no_limit() {
    let w = world().await;
    let listed = lanes_as(&w, &w.unbounded).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    let names: Vec<_> = listed.body["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["lane"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["default", "heavy", "sandbox"]);
    for lane in listed.body["lanes"].as_array().unwrap() {
        assert_eq!(lane["in_flight"], 0, "{lane}");
        assert_eq!(lane["waiting"], 0, "{lane}");
        assert_eq!(lane["oldest_wait_secs"], 0, "{lane}");
        assert!(lane["max_in_flight"].is_null(), "{lane}");
        assert!(lane["max_in_flight_per_workspace"].is_null(), "{lane}");
        assert_eq!(lane["reason"], "", "{lane}");
        assert!(lane["updated_by"].is_null(), "{lane}");
        assert!(lane["updated_at"].is_null(), "{lane}");
    }
    assert_eq!(
        lane_row(&listed.body, "default")["kinds"],
        serde_json::json!([])
    );
    assert_eq!(
        lane_row(&listed.body, "sandbox")["kinds"],
        serde_json::json!(["isolation_agent"])
    );
}

#[tokio::test]
async fn a_limit_is_set_listed_audited_and_lifted() {
    let w = world().await;
    let set = limit_as(
        &w,
        &w.unbounded,
        "sandbox",
        lane_body(Some(12), Some(4), "  pool holds 12 "),
    )
    .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.body);
    assert_eq!(set.body["lane"], "sandbox");
    assert_eq!(set.body["max_in_flight"], 12);
    assert_eq!(set.body["max_in_flight_per_workspace"], 4);

    let listed = lanes_as(&w, &w.unbounded).await;
    let sandbox = lane_row(&listed.body, "sandbox");
    assert_eq!(sandbox["max_in_flight"], 12);
    assert_eq!(sandbox["reason"], "pool holds 12");
    assert_eq!(sandbox["updated_by"], "unbounded@staff-scope.test");
    assert!(sandbox["updated_at"].is_string(), "{sandbox}");
    assert!(lane_row(&listed.body, "heavy")["max_in_flight"].is_null());
    assert_eq!(audit_count(&w.db, "queue.lane_limit_set").await, 1);

    let meta = CancelMeta::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        // The log's own `before` and `after` columns, which the audit console shows:
        // in `metadata` alone the change read as empty there.
        "SELECT json_build_object('lane', metadata->'lane', 'reason', reason, \
         'before', before, 'after', after)::text AS meta \
         FROM audit_events WHERE action = $1",
        ["queue.lane_limit_set".into()],
    ))
    .one(&w.db)
    .await
    .expect("read the audit row")
    .expect("one audit row");
    let meta: serde_json::Value = serde_json::from_str(&meta.meta).unwrap();
    assert_eq!(meta["lane"], "sandbox");
    assert!(meta["before"].is_object(), "{meta}");
    assert!(meta["before"]["max_in_flight"].is_null(), "{meta}");
    assert_eq!(meta["after"]["max_in_flight"], 12);
    assert_eq!(meta["after"]["max_in_flight_per_workspace"], 4);
    assert_eq!(meta["reason"], "pool holds 12");

    let lifted = limit_as(
        &w,
        &w.unbounded,
        "sandbox",
        lane_body(None, None, "pool is back"),
    )
    .await;
    assert_eq!(lifted.status, StatusCode::OK, "{}", lifted.body);
    assert!(lifted.body["max_in_flight"].is_null());
    assert!(lifted.body["max_in_flight_per_workspace"].is_null());
    assert_eq!(lifted.body["reason"], "pool is back");
    assert_eq!(audit_count(&w.db, "queue.lane_limit_set").await, 2);
}

#[derive(FromQueryResult)]
struct CancelMeta {
    meta: String,
}

#[tokio::test]
async fn a_malformed_lane_limit_is_refused_with_its_own_code_and_leaves_nothing() {
    let w = world().await;
    for (lane, body, code) in [
        (
            "nowhere",
            lane_body(Some(1), None, "a reason"),
            "unknown_lane",
        ),
        (
            "sandbox",
            lane_body(Some(-1), None, "a reason"),
            "invalid_max_in_flight",
        ),
        (
            "sandbox",
            lane_body(Some(100_001), None, "a reason"),
            "invalid_max_in_flight",
        ),
        (
            "sandbox",
            lane_body(None, Some(0), "a reason"),
            "invalid_max_in_flight_per_workspace",
        ),
        (
            "sandbox",
            lane_body(None, Some(100_001), "a reason"),
            "invalid_max_in_flight_per_workspace",
        ),
        (
            "sandbox",
            lane_body(Some(1), None, "  ab  "),
            "invalid_reason",
        ),
        ("sandbox", lane_body(None, None, ""), "invalid_reason"),
        (
            "sandbox",
            lane_body(Some(1), None, &"x".repeat(501)),
            "invalid_reason",
        ),
    ] {
        let bad = limit_as(&w, &w.unbounded, lane, body).await;
        assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{code}: {}", bad.body);
        assert_eq!(bad.body["code"], code);
    }
    let listed = lanes_as(&w, &w.unbounded).await;
    assert!(lane_row(&listed.body, "sandbox")["max_in_flight"].is_null());
    assert_eq!(audit_count(&w.db, "queue.lane_limit_set").await, 0);
}

#[tokio::test]
async fn a_bounded_grant_cannot_read_or_change_the_lane_limits() {
    let w = world().await;
    let read = lanes_as(&w, &w.bounded).await;
    assert_eq!(read.status, StatusCode::NOT_FOUND);
    let made = limit_as(
        &w,
        &w.bounded,
        "sandbox",
        lane_body(Some(1), None, "incident"),
    )
    .await;
    assert_eq!(made.status, StatusCode::NOT_FOUND);
    assert_eq!(audit_count(&w.db, "queue.lane_limit_set").await, 0);
    let listed = lanes_as(&w, &w.unbounded).await;
    assert!(lane_row(&listed.body, "sandbox")["max_in_flight"].is_null());
}

#[tokio::test]
async fn latency_counts_only_the_grants_own_orgs_and_clamps_its_window() {
    let w = world().await;
    task(&w.db, w.ws_a, "queued", None).await;
    task(&w.db, w.ws_a, "claimed", Some("worker-a")).await;
    task(&w.db, w.ws_b, "queued", None).await;
    task(&w.db, w.ws_b, "queued", None).await;
    task(&w.db, w.ws_b, "claimed", Some("worker-b")).await;

    let kind_of = |body: &serde_json::Value, kind: &str| {
        body["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["kind"] == kind)
            .cloned()
            .unwrap_or_else(|| panic!("no {kind} kind in {body}"))
    };

    let own = reply(
        latency(
            scope_of(&w.db, &w.bounded).await,
            Query(LatencyQuery { hours: Some(1_000) }),
        )
        .await,
    )
    .await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    assert_eq!(own.body["hours"], 168, "the window clamps to a week");
    let compile = kind_of(&own.body, "compile");
    assert_eq!(compile["queued"], 1, "{}", own.body);
    assert_eq!(compile["running"], 1, "{}", own.body);
    assert_eq!(compile["started"], 1, "{}", own.body);

    for (who, actor) in w.everything_readers() {
        let all = reply(
            latency(
                scope_of(&w.db, actor).await,
                Query(LatencyQuery { hours: Some(0) }),
            )
            .await,
        )
        .await;
        assert_eq!(all.body["hours"], 1, "{who}");
        let compile = kind_of(&all.body, "compile");
        assert_eq!(compile["queued"], 3, "{who}");
        assert_eq!(compile["running"], 2, "{who}");
        assert_eq!(compile["started"], 2, "{who}");
    }
}

/// A registry row for `worker`, last seen `seen_secs_ago` seconds ago.
async fn register_worker(db: &DatabaseConnection, worker: &str, seen_secs_ago: i64, stopped: bool) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO agentic_workers \
            (worker_id, role, host, version, max_inflight, started_at, last_seen_at, stopped_at) \
         VALUES ($1, 'worker', 'host-1', '1.2.3', 4, now() - interval '1 day', \
                 now() - make_interval(secs => $2::bigint), \
                 CASE WHEN $3 THEN now() ELSE NULL END)",
        [worker.into(), seen_secs_ago.into(), stopped.into()],
    ))
    .await
    .expect("register worker");
}

#[tokio::test]
async fn the_fleet_lists_idle_lost_stopped_and_unregistered_workers_to_an_unbounded_grant_only() {
    let w = world().await;
    register_worker(&w.db, "w-live", 5, false).await;
    register_worker(&w.db, "w-lost", 600, false).await;
    register_worker(&w.db, "w-stopped", 10, true).await;
    task(&w.db, w.ws_a, "claimed", Some("w-live")).await;
    task(&w.db, w.ws_b, "claimed", Some("w-ghost")).await;

    let state_of = |body: &serde_json::Value, id: &str| {
        body["workers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["worker_id"] == id)
            .map(|k| k["state"].as_str().unwrap().to_string())
    };

    for (who, actor) in w.everything_readers() {
        let fleet = reply(list_workers(scope_of(&w.db, actor).await).await).await;
        assert_eq!(
            state_of(&fleet.body, "w-live").as_deref(),
            Some("live"),
            "{who}"
        );
        assert_eq!(
            state_of(&fleet.body, "w-lost").as_deref(),
            Some("lost"),
            "{who}"
        );
        assert_eq!(
            state_of(&fleet.body, "w-stopped").as_deref(),
            Some("stopped"),
            "{who}"
        );
        assert_eq!(
            state_of(&fleet.body, "w-ghost").as_deref(),
            Some("unregistered"),
            "{who}"
        );
        let ids = fleet.column(Some("workers"), "worker_id");
        assert_eq!(
            &ids[..2],
            ["w-live", "w-lost"],
            "live and lost first: {ids:?}"
        );
        let live = &fleet.body["workers"][0];
        assert_eq!(live["host"], "host-1");
        assert_eq!(live["max_inflight"], 4);
        assert_eq!(live["inflight_count"], 1);
    }

    // A bounded grant keeps its reach: only workers that touched its orgs' tasks,
    // with the registry's fields beside them.
    let own = reply(list_workers(scope_of(&w.db, &w.bounded).await).await).await;
    assert_eq!(
        own.column(Some("workers"), "worker_id"),
        vec!["w-live".to_string()]
    );
    assert_eq!(own.body["workers"][0]["state"], "live");
    assert_eq!(own.body["workers"][0]["version"], "1.2.3");
}

#[tokio::test]
async fn every_write_on_the_console_leaves_an_audit_row() {
    let w = world().await;
    let dead = task(&w.db, w.ws_a, "dead", None).await;
    let gone = task(&w.db, w.ws_a, "dead", None).await;

    reply(
        reenqueue_dead(
            scope_of(&w.db, &w.bounded).await,
            staff(&w.bounded),
            Path(dead),
        )
        .await,
    )
    .await;
    reply(
        delete_dead(
            scope_of(&w.db, &w.bounded).await,
            staff(&w.bounded),
            Path(gone),
        )
        .await,
    )
    .await;
    assert_eq!(audit_count(&w.db, "queue.task.reenqueued").await, 1);
    assert_eq!(audit_count(&w.db, "queue.task.deleted").await, 1);

    // A refused fleet-wide action is no action: no row.
    reply(
        run_reaper(
            axum::extract::State(agentic_runtime::state::RunObservers::none()),
            scope_of(&w.db, &w.bounded).await,
            staff(&w.bounded),
        )
        .await,
    )
    .await;
    reply(run_retention(scope_of(&w.db, &w.bounded).await, staff(&w.bounded)).await).await;
    assert_eq!(audit_count(&w.db, "queue.reaper.run").await, 0);
    assert_eq!(audit_count(&w.db, "queue.retention.run").await, 0);

    reply(
        run_reaper(
            axum::extract::State(agentic_runtime::state::RunObservers::none()),
            scope_of(&w.db, &w.unbounded).await,
            staff(&w.unbounded),
        )
        .await,
    )
    .await;
    reply(run_retention(scope_of(&w.db, &w.unbounded).await, staff(&w.unbounded)).await).await;
    assert_eq!(audit_count(&w.db, "queue.reaper.run").await, 1);
    assert_eq!(audit_count(&w.db, "queue.retention.run").await, 1);
}

/// An app of `org`, as the console registers one.
async fn app_in(db: &DatabaseConnection, org: Uuid, workspace: Uuid, name: &str) -> Uuid {
    use sea_orm::{ActiveModelTrait, IntoActiveModel};
    let id = Uuid::new_v4();
    let now = chrono::Utc::now().fixed_offset();
    entity::apps::Model {
        id,
        slug: format!("app-{id}"),
        name: name.into(),
        org_id: org,
        project_id: workspace,
        branch: "main".into(),
        source_repo: "acme/dash".into(),
        status: "active".into(),
        source_type: "s3".into(),
        source_config: serde_json::json!({}),
        last_synced_at: None,
        manifest_override: None,
        bootstrap_pr_url: None,
        published_at: None,
        repo_path: None,
        last_promoted_by: None,
        last_promoted_at: None,
        visibility: "org".into(),
        require_second_person_to_promote: false,
        promotion_checks: None,
        llm_paused: false,
        functions_paused: false,
        function_pauses: serde_json::json!({}),
        created_at: now,
        updated_at: now,
    }
    .into_active_model()
    .reset_all()
    .insert(db)
    .await
    .expect("seed an app");
    id
}

/// A Run now of `app`'s `function`, queued as the console queues one.
async fn app_run(db: &DatabaseConnection, workspace: Uuid, app: Uuid, function: &str) -> String {
    use agentic_runtime::app_function_queue::{AppFunctionJob, enqueue_app_function_job_in};
    let app = app.to_string();
    enqueue_app_function_job_in(
        db,
        &oxy_airconductor::task_queue::DurableTaskQueue,
        AppFunctionJob {
            app_id: &app,
            function_name: function,
            workspace_id: workspace,
            policy: None,
            trigger: "manual",
            input: None,
            traceparent: None,
            concurrency: None,
        },
        None,
    )
    .await
    .expect("queue the run")
}

async fn run_status(db: &DatabaseConnection, run: &str) -> (Option<String>, String) {
    #[derive(FromQueryResult)]
    struct Row {
        task_status: Option<String>,
        queue_status: String,
    }
    let row = Row::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT r.task_status, q.queue_status FROM agentic_runs r \
         JOIN agentic_task_queue q ON q.task_id = r.id WHERE r.id = $1",
        [run.into()],
    ))
    .one(db)
    .await
    .unwrap()
    .expect("the run");
    (row.task_status, row.queue_status)
}

/// An app pause and the org switch's hold, as their mirrors write them, list
/// apart under `app_pauses` with the app's and the org's names and the runs
/// each holds. Staff drop the runs an org's switch holds: each ends
/// `cancelled`, another org's run is untouched, it is audited once, and an org
/// the switch does not hold is a 404, as is a bounded grant.
#[tokio::test]
async fn app_and_org_pauses_list_apart_and_staff_drop_what_an_org_switch_holds() {
    use agentic_runtime::function_hold::{APP_KEY, FunctionPause, org_hold, sync};
    let w = world().await;
    let a = app_in(&w.db, w.org_a, w.ws_a, "Bookkeeping").await;
    let b = app_in(&w.db, w.org_b, w.ws_b, "Menu sync").await;
    org_hold(
        &w.db,
        &a.to_string(),
        "org paused",
        "flag:pause_app_functions",
    )
    .await
    .unwrap();
    sync(
        &w.db,
        &b.to_string(),
        &[FunctionPause {
            function: APP_KEY.into(),
            cron_only: false,
            reason: "posting duplicates".into(),
            paused_by: "ana@oxy.tech".into(),
            paused_at: chrono::Utc::now(),
            until: None,
        }],
    )
    .await
    .unwrap();
    let held = app_run(&w.db, w.ws_a, a, "refresh").await;
    let other = app_run(&w.db, w.ws_b, b, "refresh").await;

    let listed = reply(list_pauses(scope_of(&w.db, &w.unbounded).await).await).await;
    assert!(
        listed.body["pauses"].as_array().unwrap().is_empty(),
        "{}",
        listed.body
    );
    let app_pauses = listed.body["app_pauses"].as_array().unwrap();
    assert_eq!(app_pauses.len(), 2, "{}", listed.body);
    let of = |scope: &str| {
        app_pauses
            .iter()
            .find(|p| p["scope"] == scope)
            .unwrap_or_else(|| panic!("{scope} in {app_pauses:?}"))
            .clone()
    };
    let org_row = of("org_functions_paused");
    assert_eq!(org_row["target"], a.to_string());
    assert_eq!(org_row["target_label"], "Bookkeeping");
    assert_eq!(org_row["org_id"], w.org_a.to_string());
    assert!(org_row["org_label"].is_string(), "{org_row}");
    assert_eq!(org_row["held_runs"], 1);
    let app_row = of("app_functions_paused");
    assert_eq!(app_row["target"], b.to_string());
    assert_eq!(app_row["reason"], "posting duplicates");
    assert_eq!(app_row["held_runs"], 1);

    let refused = reply(
        discard_org_held(
            scope_of(&w.db, &w.bounded).await,
            staff(&w.bounded),
            Path(w.org_a),
        )
        .await,
    )
    .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "a bounded grant");
    let not_held = reply(
        discard_org_held(
            scope_of(&w.db, &w.unbounded).await,
            staff(&w.unbounded),
            Path(w.org_b),
        )
        .await,
    )
    .await;
    assert_eq!(not_held.status, StatusCode::NOT_FOUND, "{}", not_held.body);
    assert_eq!(not_held.body["code"], "org_not_held");

    let dropped = reply(
        discard_org_held(
            scope_of(&w.db, &w.unbounded).await,
            staff(&w.unbounded),
            Path(w.org_a),
        )
        .await,
    )
    .await;
    assert_eq!(dropped.status, StatusCode::OK, "{}", dropped.body);
    assert_eq!(dropped.body["apps"], 1);
    assert_eq!(dropped.body["discarded"], 1);
    assert_eq!(
        run_status(&w.db, &held).await,
        (Some("cancelled".to_string()), "cancelled".to_string())
    );
    assert_eq!(run_status(&w.db, &other).await.1, "queued");
    assert_eq!(audit_count(&w.db, "queue.org_held_discarded").await, 1);
}

/// An app or org pause is not resumed here: the copy deleted, the held runs
/// would be claimed before the reconcile wrote it back, and admission would
/// fail them. `DELETE` answers 409 and the row stays; a staff pause still goes.
#[tokio::test]
async fn an_app_or_org_pause_is_lifted_where_it_was_set_not_here() {
    use agentic_runtime::function_hold::org_hold;
    let w = world().await;
    let a = app_in(&w.db, w.org_a, w.ws_a, "Bookkeeping").await;
    org_hold(
        &w.db,
        &a.to_string(),
        "org paused",
        "flag:pause_app_functions",
    )
    .await
    .unwrap();
    let listed = reply(list_pauses(scope_of(&w.db, &w.unbounded).await).await).await;
    let id: Uuid = listed.body["app_pauses"][0]["id"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("an org pause in {}", listed.body));

    let refused = reply(
        delete_pause(
            scope_of(&w.db, &w.unbounded).await,
            staff(&w.unbounded),
            Path(id),
        )
        .await,
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.body);
    assert_eq!(refused.body["code"], "pause_lifted_at_its_source");
    let still = reply(list_pauses(scope_of(&w.db, &w.unbounded).await).await).await;
    assert_eq!(still.body["app_pauses"][0]["id"], id.to_string());
    assert_eq!(audit_count(&w.db, "queue.resumed").await, 0);
}
