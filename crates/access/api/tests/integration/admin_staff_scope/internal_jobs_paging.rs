//! `/admin/internal-jobs/tasks` — the bounded, keyset-paged list, and the pause kinds
//! `/latency` offers. Each case owns its database, so every seeded row is the whole
//! queue and ids are still compared by value, never by a global count.

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use oxy_api_admin::internal_jobs::{LatencyQuery, TasksQuery, get_task, latency};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, FromQueryResult, Statement};
use uuid::Uuid;

use super::fixture::{Reply, World, reply, scope_of, world};
use super::internal_jobs::{list, only_status, sorted, task};

const PAGE: u64 = 2;

/// Put `ids` at one instant, `minutes_ago` back: one statement, so they tie exactly.
async fn tie_at(db: &DatabaseConnection, ids: &[&String], minutes_ago: i32) {
    let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue \
         SET created_at = now() - make_interval(mins => $2::int), \
             updated_at = now() - make_interval(mins => $2::int) \
         WHERE task_id = ANY($1)",
        [ids.into(), minutes_ago.into()],
    ))
    .await
    .expect("place tasks in time");
}

/// `ids` in the order the class lists them: newest first, the id breaking a tie.
async fn expected_order(db: &DatabaseConnection, ids: &[String], col: &str) -> Vec<String> {
    #[derive(FromQueryResult)]
    struct Id {
        task_id: String,
    }
    Id::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "SELECT task_id FROM agentic_task_queue WHERE task_id = ANY($1) \
             ORDER BY {col} DESC, task_id DESC"
        ),
        [ids.to_vec().into()],
    ))
    .all(db)
    .await
    .expect("read the order")
    .into_iter()
    .map(|r| r.task_id)
    .collect()
}

/// Five tasks in `status`: two tie at one instant, two at another, one alone.
async fn seed_five(w: &World, status: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(task(&w.db, w.ws_a, status, None).await);
    }
    tie_at(&w.db, &[&ids[0], &ids[1]], 10).await;
    tie_at(&w.db, &[&ids[2], &ids[3]], 20).await;
    tie_at(&w.db, &[&ids[4]], 30).await;
    ids
}

/// The `after_at` and `after_id` of a reply's `rel="next"` link, as a client follows it.
fn next_cursor(link: &str) -> Option<(String, String)> {
    let next = link
        .split(", ")
        .find(|part| part.contains("rel=\"next\""))?;
    let url = next.trim_start_matches('<').split('>').next()?;
    let query = url.split_once('?')?.1;
    let get = |key: &str| {
        query.split('&').find_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            (k == key).then(|| v.replace("%3A", ":"))
        })
    };
    Some((get("after_at")?, get("after_id")?))
}

fn page_after(base: &TasksQuery, cursor: Option<(String, String)>, limit: u64) -> TasksQuery {
    let (after_at, after_id) = cursor.unzip();
    TasksQuery {
        status: base.status.clone(),
        limit: Some(limit),
        after_at,
        after_id,
        ..Default::default()
    }
}

/// Follow `rel="next"` from the first page, `PAGE` rows at a time.
async fn walk(w: &World, base: &TasksQuery) -> Vec<Vec<String>> {
    let mut pages = Vec::new();
    let mut cursor = None;
    loop {
        let r = list(w, &w.unbounded, page_after(base, cursor.take(), PAGE)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        pages.push(r.column(None, "task_id"));
        match next_cursor(&r.link) {
            Some(next) => cursor = Some(next),
            None => return pages,
        }
        assert!(pages.len() < 10, "the cursor never ends: {pages:?}");
    }
}

#[tokio::test]
async fn the_cursor_pages_the_live_class_without_a_repeat_or_a_skip() {
    let w = world().await;
    let ids = seed_five(&w, "queued").await;
    let expected = expected_order(&w.db, &ids, "created_at").await;

    let pages = walk(&w, &TasksQuery::default()).await;
    let sizes: Vec<usize> = pages.iter().map(Vec::len).collect();
    assert_eq!(sizes, vec![2, 2, 1], "{pages:?}");
    assert_eq!(pages.concat(), expected);
}

#[tokio::test]
async fn the_cursor_pages_the_finished_class_without_a_repeat_or_a_skip() {
    let w = world().await;
    let ids = seed_five(&w, "completed").await;
    let expected = expected_order(&w.db, &ids, "updated_at").await;

    let pages = walk(&w, &only_status("completed")).await;
    let sizes: Vec<usize> = pages.iter().map(Vec::len).collect();
    assert_eq!(sizes, vec![2, 2, 1], "{pages:?}");
    assert_eq!(pages.concat(), expected);
}

#[tokio::test]
async fn a_live_row_updated_between_two_pages_is_neither_repeated_nor_shifts_the_rest() {
    let w = world().await;
    let ids = seed_five(&w, "queued").await;
    let expected = expected_order(&w.db, &ids, "created_at").await;

    let first = list(
        &w,
        &w.unbounded,
        page_after(&TasksQuery::default(), None, 2),
    )
    .await;
    let seen = first.column(None, "task_id");
    assert_eq!(seen, expected[..2].to_vec());

    // One row already read and one not yet read are touched: claimed, updated just now.
    w.db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue \
         SET queue_status = 'claimed', worker_id = 'w-1', updated_at = now() \
         WHERE task_id = ANY($1)",
        [vec![expected[0].clone(), expected[3].clone()].into()],
    ))
    .await
    .expect("touch two rows");

    let rest = list(
        &w,
        &w.unbounded,
        page_after(&TasksQuery::default(), next_cursor(&first.link), 10),
    )
    .await;
    assert_eq!(rest.column(None, "task_id"), expected[2..].to_vec());
}

#[tokio::test]
async fn only_the_first_page_counts_and_a_cursor_page_sends_no_total() {
    let w = world().await;
    seed_five(&w, "queued").await;

    let first = list(
        &w,
        &w.unbounded,
        page_after(&TasksQuery::default(), None, 2),
    )
    .await;
    assert_eq!(first.total, Some(5), "{}", first.link);
    let second = list(
        &w,
        &w.unbounded,
        page_after(&TasksQuery::default(), next_cursor(&first.link), 2),
    )
    .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);
    assert_eq!(second.total, None);
    assert!(second.has_next());
}

async fn assert_refused(r: Reply, code: &str) {
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.body);
    assert_eq!(r.body["code"], code, "{}", r.body);
}

#[tokio::test]
async fn a_bad_cursor_or_window_is_a_400_with_its_own_code() {
    let w = world().await;
    let with = |at: Option<&str>, id: Option<&str>, since: Option<&str>| TasksQuery {
        after_at: at.map(str::to_string),
        after_id: id.map(str::to_string),
        since: since.map(str::to_string),
        ..Default::default()
    };
    assert_refused(
        list(
            &w,
            &w.unbounded,
            with(Some("2026-12-19T00:00:00Z"), None, None),
        )
        .await,
        "invalid_cursor",
    )
    .await;
    assert_refused(
        list(&w, &w.unbounded, with(None, Some("task-1"), None)).await,
        "invalid_cursor",
    )
    .await;
    assert_refused(
        list(
            &w,
            &w.unbounded,
            with(Some("last week"), Some("task-1"), None),
        )
        .await,
        "invalid_cursor",
    )
    .await;
    assert_refused(
        list(&w, &w.unbounded, with(None, None, Some("2w"))).await,
        "invalid_since",
    )
    .await;
}

#[tokio::test]
async fn a_finished_view_reads_its_window_and_the_live_view_ignores_it() {
    let w = world().await;
    let recent = task(&w.db, w.ws_a, "failed", None).await;
    let old = task(&w.db, w.ws_a, "failed", None).await;
    let live = task(&w.db, w.ws_a, "queued", None).await;
    // Two days back: outside the default 24h, inside 7d.
    tie_at(&w.db, &[&old], 2 * 24 * 60).await;
    tie_at(&w.db, &[&live], 40 * 24 * 60).await;

    let ids = |q: TasksQuery| async {
        let r = list(&w, &w.unbounded, q).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        sorted(r.column(None, "task_id"))
    };
    let failed = |since: Option<&str>| TasksQuery {
        since: since.map(str::to_string),
        ..only_status("failed")
    };
    assert_eq!(ids(failed(None)).await, vec![recent.clone()]);
    assert_eq!(ids(failed(Some("1h"))).await, vec![recent.clone()]);
    assert_eq!(
        ids(failed(Some("7d"))).await,
        sorted(vec![recent.clone(), old.clone()])
    );
    // A forty-day-old live task is still live, whatever window is asked.
    let live_view = TasksQuery {
        since: Some("1h".into()),
        ..Default::default()
    };
    assert_eq!(ids(live_view).await, vec![live]);
}

/// A task for a run of `source_type` in `workspace`, a child of `parent` when given.
async fn run_task(w: &World, workspace: Uuid, source_type: &str, parent: Option<&str>) -> String {
    // A child's id is `<parent>.<n>`: the queue derives the root from the id and the
    // run chain together.
    let id = match parent {
        Some(parent) => format!("{parent}.1"),
        None => format!("task-{}", Uuid::new_v4()),
    };
    // The run names its parent run.
    match parent {
        None => {
            agentic_runtime::crud::runs::insert_run(
                &w.db,
                &id,
                "q",
                None,
                source_type,
                None,
                workspace,
            )
            .await
        }
        Some(parent) => {
            agentic_runtime::crud::runs::insert_run_with_parent(
                &w.db,
                &id,
                parent,
                "q",
                source_type,
                None,
                0,
                workspace,
            )
            .await
        }
    }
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
    oxy_airconductor::crud::queue::enqueue_task(
        &w.db,
        &id,
        &id,
        parent,
        &spec,
        None,
        TaskScope::Global,
    )
    .await
    .expect("enqueue");
    id
}

async fn pause_kinds_of(w: &World, who: &oxy_authz::AuthenticatedUser) -> Vec<String> {
    let r = reply(
        latency(
            scope_of(&w.db, who).await,
            Query(LatencyQuery { hours: Some(1) }),
        )
        .await,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    r.body["pause_kinds"]
        .as_array()
        .unwrap_or_else(|| panic!("no pause_kinds in {}", r.body))
        .iter()
        .map(|k| k.as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn pause_kinds_are_the_root_runs_source_types_with_live_work() {
    let w = world().await;
    let root = run_task(&w, w.ws_a, "compile", None).await;
    run_task(&w, w.ws_a, "child_only_kind", Some(&root)).await;
    run_task(&w, w.ws_b, "airway", None).await;
    // Finished work holds nothing: its kind is not offered.
    task(&w.db, w.ws_a, "completed", None).await;
    run_task(&w, w.ws_a, "done_kind", None).await;
    w.db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue SET queue_status = 'completed' \
         WHERE run_id IN (SELECT id FROM agentic_runs WHERE source_type = 'done_kind')",
        [],
    ))
    .await
    .expect("finish one");

    let unbounded = reply(
        latency(
            scope_of(&w.db, &w.unbounded).await,
            Query(LatencyQuery { hours: Some(1) }),
        )
        .await,
    )
    .await;
    let per_task_kinds: Vec<&str> = unbounded.body["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["kind"].as_str().unwrap())
        .collect();
    assert!(
        per_task_kinds.contains(&"child_only_kind"),
        "{per_task_kinds:?}"
    );

    assert_eq!(
        pause_kinds_of(&w, &w.unbounded).await,
        vec!["airway", "compile"]
    );
    // A grant bounded to org A never sees org B's kind.
    assert_eq!(pause_kinds_of(&w, &w.bounded).await, vec!["compile"]);
}

#[tokio::test]
async fn kind_unknown_lists_the_tasks_nothing_names() {
    let w = world().await;
    let named = task(&w.db, w.ws_a, "queued", None).await;
    let nameless = task(&w.db, w.ws_a, "queued", None).await;
    // No run source type and no spec type: nothing names it.
    w.db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_runs SET source_type = NULL WHERE id = $1",
        [nameless.clone().into()],
    ))
    .await
    .expect("strip its run's source type");
    w.db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue SET spec = '{}'::jsonb WHERE task_id = $1",
        [nameless.clone().into()],
    ))
    .await
    .expect("strip its spec");

    let kind = |k: &str| TasksQuery {
        kind: Some(k.into()),
        ..Default::default()
    };
    assert_eq!(
        list(&w, &w.unbounded, kind("unknown"))
            .await
            .column(None, "task_id"),
        vec![nameless]
    );
    assert_eq!(
        list(&w, &w.unbounded, kind("compile"))
            .await
            .column(None, "task_id"),
        vec![named]
    );
}

#[tokio::test]
async fn last_error_shows_and_searches_only_for_a_retried_or_failed_task() {
    let w = world().await;
    let id = task(&w.db, w.ws_a, "queued", None).await;
    let set = |attempt: i32| {
        w.db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE agentic_task_queue SET last_error = 'stale-boom-marker', retry_attempt = $2 \
             WHERE task_id = $1",
            [id.clone().into(), attempt.into()],
        ))
    };
    let detail = || async {
        reply(get_task(scope_of(&w.db, &w.unbounded).await, Path(id.clone())).await).await
    };
    let search = || {
        list(
            &w,
            &w.unbounded,
            TasksQuery {
                q: Some("stale-boom-marker".into()),
                ..Default::default()
            },
        )
    };

    set(0).await.expect("fresh enqueue");
    assert!(detail().await.body["task"]["last_error"].is_null());
    assert!(search().await.column(None, "task_id").is_empty());

    set(1).await.expect("a retry spent");
    assert_eq!(
        detail().await.body["task"]["last_error"],
        "stale-boom-marker"
    );
    assert_eq!(search().await.column(None, "task_id"), vec![id.clone()]);

    // A task that ended `failed` on its first attempt shows why too.
    set(0).await.expect("no retry spent");
    w.db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue SET queue_status = 'failed' WHERE task_id = $1",
        [id.clone().into()],
    ))
    .await
    .expect("the task fails");
    assert_eq!(
        detail().await.body["task"]["last_error"],
        "stale-boom-marker"
    );
    // A failed task is in the finished class, which the list reads only when
    // asked for it.
    let failed = list(
        &w,
        &w.unbounded,
        TasksQuery {
            q: Some("stale-boom-marker".into()),
            status: Some("failed".into()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(failed.column(None, "task_id"), vec![id.clone()]);
}
