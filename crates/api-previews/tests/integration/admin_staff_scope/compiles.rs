//! `/admin/compiles/*` — the compile boundary's operator surface. A revision belongs
//! to a workspace and a workspace to an org, and two of these routes WRITE: they
//! enqueue a compile, or repoint which revision a tenant's workspace serves.

use axum::Json;
use axum::extract::{OriginalUri, Path, Query, State};
use axum::http::StatusCode;
use chrono::Utc;
use entity::{revisions, workspaces};
use oxy_api_previews::admin::compiles::backfill::backfill_uncompiled;
use oxy_api_previews::admin::compiles::batch::{
    BatchPromoteRequest, BatchRunRequest, batch_promote, batch_run_compile,
};
use oxy_api_previews::admin::compiles::crud::{
    ListQuery, RunCompileRequest, get_compile, list_compiles, promote_to_revision, run_compile_now,
};
use oxy_api_previews::admin::compiles::source::CompileSource;
use oxy_api_previews::admin::compiles::workspaces::{WorkspacesQuery, list_workspaces};
use sea_orm::{
    ActiveModelTrait, ActiveValue, DatabaseBackend, DatabaseConnection, EntityTrait,
    FromQueryResult, Statement,
};
use uuid::Uuid;

use super::fixture::{World, reply, scope_of, world};

/// The compile host `oxy-server` wires into `AppState`, as a handler's state.
/// The URI the history list builds its `Link` from, as the router hands it.
fn compiles_uri() -> OriginalUri {
    OriginalUri("/api/admin/compiles".parse().unwrap())
}

/// The console's router state: the real compile host and the durable run
/// queue `oxy-server` wires.
fn host() -> State<oxy_api_previews::admin::compiles::CompileConsole> {
    State(oxy_api_previews::admin::compiles::CompileConsole {
        host: oxy_compile_runtime::reconcile::enqueue::compile_host(std::sync::Arc::new(
            agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
        )),
        run_queue: std::sync::Arc::new(agentic_runtime::run_queue::DurableRunQueue),
    })
}

/// A `ready` `main` revision of `workspace` — promotable.
async fn revision(db: &DatabaseConnection, workspace: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    let now = Utc::now().fixed_offset();
    revisions::ActiveModel {
        revision_id: ActiveValue::Set(id),
        workspace_id: ActiveValue::Set(workspace),
        // One SHA per row: `idx_revisions_idempotent_ready_main` allows one ready
        // `main` revision per (workspace, git_sha), so a fixed SHA collides as soon
        // as a test seeds two in one workspace.
        git_sha: ActiveValue::Set(id.simple().to_string()),
        branch: ActiveValue::Set(Some("main".into())),
        schema_version: ActiveValue::Set(1),
        status: ActiveValue::Set("ready".into()),
        kind: ActiveValue::Set("main".into()),
        owner_user_id: ActiveValue::Set(None),
        compiler_version: ActiveValue::Set("test".into()),
        started_at: ActiveValue::Set(now),
        finished_at: ActiveValue::Set(Some(now)),
        file_count_seen: ActiveValue::Set(0),
        file_count_compiled: ActiveValue::Set(0),
        file_count_failed: ActiveValue::Set(0),
        error_summary: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed revision");
    id
}

struct Revisions {
    a: Uuid,
    b: Uuid,
    orphan: Uuid,
}

async fn seed_revisions(w: &World) -> Revisions {
    Revisions {
        a: revision(&w.db, w.ws_a).await,
        b: revision(&w.db, w.ws_b).await,
        orphan: revision(&w.db, w.ws_orphan).await,
    }
}

async fn current_revision(db: &DatabaseConnection, workspace: Uuid) -> Option<Uuid> {
    workspaces::Entity::find_by_id(workspace)
        .one(db)
        .await
        .expect("read workspace")
        .expect("workspace exists")
        .current_revision_id
}

#[derive(FromQueryResult)]
struct Count {
    n: i64,
}

/// Compile runs enqueued for `workspace` — what a `run` or a backfill leaves behind.
async fn compiles_enqueued(db: &DatabaseConnection, workspace: Uuid) -> i64 {
    Count::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) AS n FROM agentic_runs \
         WHERE workspace_id = $1 AND source_type = 'compile'",
        [workspace.into()],
    ))
    .one(db)
    .await
    .expect("count compile runs")
    .map_or(0, |c| c.n)
}

#[tokio::test]
async fn a_bounded_grant_lists_and_reads_only_its_own_orgs_revisions() {
    let w = world().await;
    let rev = seed_revisions(&w).await;

    let listed = reply(
        list_compiles(
            scope_of(&w.db, &w.bounded).await,
            compiles_uri(),
            Query(ListQuery::default()),
        )
        .await,
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(
        listed.column(None, "revision_id"),
        vec![rev.a.to_string()],
        "another tenant's compile history is listed"
    );
    for query in [
        ListQuery {
            org_id: Some(w.org_b),
            ..ListQuery::default()
        },
        ListQuery {
            workspace_id: Some(w.ws_b),
            ..ListQuery::default()
        },
    ] {
        let asked = reply(
            list_compiles(
                scope_of(&w.db, &w.bounded).await,
                compiles_uri(),
                Query(query),
            )
            .await,
        )
        .await;
        assert!(
            asked.column(None, "revision_id").is_empty(),
            "a filter naming org B returned org B's revisions"
        );
    }

    let overview = reply(
        list_workspaces(
            scope_of(&w.db, &w.bounded).await,
            Query(WorkspacesQuery::default()),
        )
        .await,
    )
    .await;
    assert_eq!(
        overview.column(Some("rows"), "workspace_id"),
        vec![w.ws_a.to_string()]
    );

    // By id: the same 404 a revision that does not exist gets.
    let missing =
        reply(get_compile(scope_of(&w.db, &w.bounded).await, Path(Uuid::new_v4())).await).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    for id in [rev.b, rev.orphan] {
        let read = reply(get_compile(scope_of(&w.db, &w.bounded).await, Path(id)).await).await;
        assert_eq!(read.status, StatusCode::NOT_FOUND, "read revision {id}");
        assert_eq!(read.body["code"], missing.body["code"]);
    }
    let mine = reply(get_compile(scope_of(&w.db, &w.bounded).await, Path(rev.a)).await).await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.body);
}

/// The two writes. Repointing a workspace changes what a tenant's users are served.
#[tokio::test]
async fn a_bounded_grant_cannot_compile_or_repoint_another_orgs_workspace() {
    let w = world().await;
    let rev = seed_revisions(&w).await;

    for ws in [w.ws_b, w.ws_orphan] {
        let run = reply(
            run_compile_now(
                host(),
                scope_of(&w.db, &w.bounded).await,
                Json(RunCompileRequest {
                    workspace_id: ws,
                    git_sha: None,
                    branch: None,
                    promote: true,
                    source: Default::default(),
                }),
            )
            .await,
        )
        .await;
        assert_eq!(run.status, StatusCode::NOT_FOUND, "compiled {ws}");
        assert_eq!(compiles_enqueued(&w.db, ws).await, 0);
    }
    for (id, ws) in [(rev.b, w.ws_b), (rev.orphan, w.ws_orphan)] {
        let promoted =
            reply(promote_to_revision(scope_of(&w.db, &w.bounded).await, Path(id)).await).await;
        assert_eq!(promoted.status, StatusCode::NOT_FOUND, "promoted {id}");
        assert_eq!(promoted.body["code"], "revision_not_found");
        assert_eq!(
            current_revision(&w.db, ws).await,
            None,
            "{ws} was repointed"
        );
    }

    // Ids in a body, where no path guard can see them: fenced per item, and an
    // out-of-scope id reads as not found.
    let batch = reply(
        batch_run_compile(
            host(),
            scope_of(&w.db, &w.bounded).await,
            Json(BatchRunRequest {
                workspace_ids: vec![w.ws_a, w.ws_b, w.ws_orphan],
                promote: false,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(batch.body["enqueued"], 1, "{}", batch.body);
    assert_eq!(compiles_enqueued(&w.db, w.ws_a).await, 1);
    assert_eq!(compiles_enqueued(&w.db, w.ws_b).await, 0);
    assert_eq!(
        batch.body["results"][1]["error"],
        format!("workspace {} not found", w.ws_b)
    );

    let batch = reply(
        batch_promote(
            scope_of(&w.db, &w.bounded).await,
            Json(BatchPromoteRequest {
                revision_ids: vec![rev.a, rev.b, rev.orphan],
            }),
        )
        .await,
    )
    .await;
    assert_eq!(batch.body["promoted"], 1, "{}", batch.body);
    assert_eq!(current_revision(&w.db, w.ws_a).await, Some(rev.a));
    assert_eq!(current_revision(&w.db, w.ws_b).await, None);
    assert_eq!(current_revision(&w.db, w.ws_orphan).await, None);
}

/// A bounded grant backfills its own orgs' uncompiled workspaces, not the fleet's.
#[tokio::test]
async fn a_bounded_grants_backfill_compiles_only_its_own_orgs_workspaces() {
    let w = world().await;

    let backfill =
        reply(backfill_uncompiled(host(), scope_of(&w.db, &w.bounded).await).await).await;
    assert_eq!(backfill.status, StatusCode::OK);
    assert_eq!(backfill.body["enqueued"], 1, "{}", backfill.body);
    assert_eq!(compiles_enqueued(&w.db, w.ws_a).await, 1);
    assert_eq!(compiles_enqueued(&w.db, w.ws_b).await, 0);
    assert_eq!(compiles_enqueued(&w.db, w.ws_orphan).await, 0);

    // Unchanged for an all-orgs grant: every uncompiled workspace on the deployment.
    let backfill =
        reply(backfill_uncompiled(host(), scope_of(&w.db, &w.unbounded).await).await).await;
    assert_eq!(backfill.body["enqueued"], 3, "{}", backfill.body);
    assert_eq!(compiles_enqueued(&w.db, w.ws_b).await, 1);
}

/// History pages on `Link`: the next page is `offset + limit` with the filter
/// carried, revisions started at the same instant are neither repeated nor
/// skipped, and the last page offers no next.
#[tokio::test]
async fn compile_history_pages_by_link_without_repeating_a_row() {
    let w = world().await;
    let mut seeded = Vec::new();
    for _ in 0..3 {
        seeded.push(revision(&w.db, w.ws_a).await.to_string());
    }
    let only_a = |offset: Option<u64>| ListQuery {
        workspace_id: Some(w.ws_a),
        limit: Some(2),
        offset,
        ..ListQuery::default()
    };
    let uri = format!("/api/admin/compiles?workspace_id={}&limit=2", w.ws_a);

    let first = reply(
        list_compiles(
            scope_of(&w.db, &w.bounded).await,
            OriginalUri(uri.parse().unwrap()),
            Query(only_a(None)),
        )
        .await,
    )
    .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert!(
        first.has_next(),
        "three revisions at two a page: {}",
        first.link
    );
    assert!(
        first.link.contains("offset=2") && first.link.contains(&w.ws_a.to_string()),
        "{}",
        first.link
    );
    assert_eq!(first.total, None, "the history counts nothing");

    let second = reply(
        list_compiles(
            scope_of(&w.db, &w.bounded).await,
            OriginalUri(format!("{uri}&offset=2").parse().unwrap()),
            Query(only_a(Some(2))),
        )
        .await,
    )
    .await;
    assert!(!second.has_next(), "{}", second.link);

    let mut listed = first.column(None, "revision_id");
    listed.extend(second.column(None, "revision_id"));
    let mut expected = seeded;
    listed.sort();
    expected.sort();
    assert_eq!(
        listed, expected,
        "a row repeated or went missing across pages"
    );
}

/// Control: unbounded staff list, read and repoint every tenant's revisions.
#[tokio::test]
async fn unbounded_staff_operate_every_tenants_compiles() {
    let w = world().await;
    let rev = seed_revisions(&w).await;

    for (who, actor) in w.everything_readers() {
        let listed = reply(
            list_compiles(
                scope_of(&w.db, actor).await,
                compiles_uri(),
                Query(ListQuery::default()),
            )
            .await,
        )
        .await;
        let ids = listed.column(None, "revision_id");
        for id in [rev.a, rev.b, rev.orphan] {
            assert!(ids.contains(&id.to_string()), "{who} lost revision {id}");
        }
        let overview = reply(
            list_workspaces(
                scope_of(&w.db, actor).await,
                Query(WorkspacesQuery::default()),
            )
            .await,
        )
        .await;
        assert_eq!(
            overview.column(Some("rows"), "workspace_id").len(),
            3,
            "{who}"
        );
        let read = reply(get_compile(scope_of(&w.db, actor).await, Path(rev.b)).await).await;
        assert_eq!(read.status, StatusCode::OK, "{who}: {}", read.body);
    }

    let promoted =
        reply(promote_to_revision(scope_of(&w.db, &w.unbounded).await, Path(rev.b)).await).await;
    assert_eq!(promoted.status, StatusCode::OK, "{}", promoted.body);
    assert_eq!(current_revision(&w.db, w.ws_b).await, Some(rev.b));
    let promoted =
        reply(promote_to_revision(scope_of(&w.db, &w.owner).await, Path(rev.orphan)).await).await;
    assert_eq!(promoted.status, StatusCode::OK, "{}", promoted.body);
}

async fn runs_of(db: &DatabaseConnection, workspace: Uuid, source_type: &str) -> i64 {
    Count::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) AS n FROM agentic_runs WHERE workspace_id = $1 AND source_type = $2",
        [workspace.into(), source_type.into()],
    ))
    .one(db)
    .await
    .expect("count runs")
    .map_or(0, |c| c.n)
}

/// `"source": "git"` is opt-in, and a request that could never compile is
/// answered with a 400 instead of being queued to fail: there is an operator
/// waiting on the response. One that can is queued as the kind a worker takes.
#[tokio::test]
async fn a_git_source_compile_is_checked_then_queued_as_its_own_kind() {
    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
    let w = world().await;
    let scope = scope_of(&w.db, &w.bounded).await;
    let run = |git_sha: &str| {
        run_compile_now(
            host(),
            scope.clone(),
            Json(RunCompileRequest {
                workspace_id: w.ws_a,
                git_sha: Some(git_sha.to_string()),
                branch: Some("main".into()),
                promote: true,
                source: CompileSource::Git,
            }),
        )
    };

    let no_remote = reply(run(SHA).await).await;
    assert_eq!(no_remote.status, StatusCode::BAD_REQUEST);
    assert_eq!(no_remote.body["code"], "no_remote");

    let mut backed: workspaces::ActiveModel = workspaces::Entity::find_by_id(w.ws_a)
        .one(&w.db)
        .await
        .unwrap()
        .unwrap()
        .into();
    backed.git_remote_url = ActiveValue::Set(Some("https://github.com/acme/analytics.git".into()));
    backed
        .update(&w.db)
        .await
        .expect("give the workspace a remote");

    let not_a_commit = reply(run("main").await).await;
    assert_eq!(not_a_commit.status, StatusCode::BAD_REQUEST);
    assert_eq!(not_a_commit.body["code"], "not_a_commit");
    assert_eq!(runs_of(&w.db, w.ws_a, "compile_git").await, 0);

    let queued = reply(run(SHA).await).await;
    assert_eq!(queued.status, StatusCode::OK, "{}", queued.body);
    assert_eq!(runs_of(&w.db, w.ws_a, "compile_git").await, 1);
    assert_eq!(
        runs_of(&w.db, w.ws_a, "compile").await,
        0,
        "a git compile must not be queued as the kind only the Factory takes"
    );
}

// A working-copy compile only a node that holds the files can claim.
//
// INC-164: prod has no IDE node, so `compile` (`from_git: false`) rows queued by
// "Run compile now" were never claimed. The default source now resolves the
// workspace's branch on GitHub first, as `compile_request` does.

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

/// A workspace GitHub serves (`acme/analytics`, PAT connection) with a promoted
/// revision, so a commit compile may claim it. `main` is at `HEAD` when
/// `branch_exists`; otherwise GitHub answers 404 for it.
async fn github_workspace(w: &World, branch_exists: bool) -> (wiremock::MockServer, Uuid) {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let github = MockServer::start().await;
    // SAFETY: nextest runs each test in its own process (`test_db_with` asserts it).
    unsafe { std::env::set_var("GITHUB_API_URL", github.uri()) };
    if branch_exists {
        Mock::given(method("GET"))
            .and(path("/repos/acme/analytics/commits/heads/main"))
            .respond_with(ResponseTemplate::new(200).set_body_string(HEAD))
            .mount(&github)
            .await;
    }
    let ws = crate::compile_from_git::seed_workspace(&w.db, None).await;
    let rev = revision(&w.db, ws).await;
    let mut row: workspaces::ActiveModel = workspaces::Entity::find_by_id(ws)
        .one(&w.db)
        .await
        .unwrap()
        .unwrap()
        .into();
    row.current_revision_id = ActiveValue::Set(Some(rev));
    row.update(&w.db).await.expect("promote a revision");
    (github, ws)
}

#[tokio::test]
async fn run_compile_now_queues_the_commit_github_has_when_it_can_serve_the_branch() {
    let w = world().await;
    let (_github, ws) = github_workspace(&w, true).await;

    let body = RunCompileRequest {
        workspace_id: ws,
        git_sha: None,
        branch: None,
        promote: true,
        source: CompileSource::default(),
    };
    let queued =
        reply(run_compile_now(host(), scope_of(&w.db, &w.unbounded).await, Json(body)).await).await;
    assert_eq!(queued.status, StatusCode::OK, "{}", queued.body);
    assert_eq!(
        runs_of(&w.db, ws, "compile").await,
        0,
        "a working-copy compile no node here can claim"
    );
    assert_eq!(runs_of(&w.db, ws, "compile_git").await, 1);
    let at_head = Count::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) AS n FROM agentic_task_queue WHERE spec->>'workspace_id' = $1 \
         AND spec->>'git_sha' = $2 AND spec->>'from_git' = 'true'",
        [ws.to_string().into(), HEAD.into()],
    ))
    .one(&w.db)
    .await
    .unwrap()
    .unwrap();
    assert_eq!(at_head.n, 1);
}

/// GitHub cannot serve the branch and this process holds no working copy: the
/// operator is told why, and nothing is queued for a node that does not exist.
#[tokio::test]
async fn a_compile_nothing_here_can_claim_is_refused_not_queued() {
    use oxy_api_previews::admin::compiles::source::{CompileVia, enqueue_main};
    use oxy_compile_runtime::request::Refusal;
    let w = world().await;
    let (_github, ws) = github_workspace(&w, false).await;

    let refused = enqueue_main(
        CompileVia {
            db: &w.db,
            host: &oxy_compile_runtime::reconcile::enqueue::compile_host(std::sync::Arc::new(
                agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
            )),
            run_queue: &agentic_runtime::run_queue::DurableRunQueue,
        },
        ws,
        None,
        None,
        true,
        false,
    )
    .await
    .expect_err("no commit and no working copy");
    assert!(
        matches!(refused, Refusal::NeedsWorkingCopy { .. }),
        "{refused:?}"
    );
    assert!(
        refused.to_string().contains("holds no working copy"),
        "{refused}"
    );
    assert_eq!(runs_of(&w.db, ws, "compile").await, 0);
    assert_eq!(runs_of(&w.db, ws, "compile_git").await, 0);
    let rows = Count::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) AS n FROM agentic_task_queue".to_string(),
    ))
    .one(&w.db)
    .await
    .unwrap()
    .unwrap();
    assert_eq!(rows.n, 0, "a refused compile wrote a queue row");

    // No default branch recorded and none named: the same refusal, not a guess.
    let no_branch = enqueue_main(
        CompileVia {
            db: &w.db,
            host: &oxy_compile_runtime::reconcile::enqueue::compile_host(std::sync::Arc::new(
                agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
            )),
            run_queue: &agentic_runtime::run_queue::DurableRunQueue,
        },
        w.ws_a,
        None,
        None,
        true,
        false,
    )
    .await
    .expect_err("nothing says which branch to ask GitHub about");
    assert!(matches!(no_branch, Refusal::Conflict(_)), "{no_branch:?}");
}

/// A process that does hold the workspace's files compiles them, as it always did.
#[tokio::test]
async fn a_process_that_owns_the_working_copy_still_compiles_it() {
    use oxy_api_previews::admin::compiles::source::{CompileVia, enqueue_main};
    let w = world().await;
    let (_github, ws) = github_workspace(&w, false).await;

    enqueue_main(
        CompileVia {
            db: &w.db,
            host: &oxy_compile_runtime::reconcile::enqueue::compile_host(std::sync::Arc::new(
                agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
            )),
            run_queue: &agentic_runtime::run_queue::DurableRunQueue,
        },
        ws,
        None,
        None,
        true,
        true,
    )
    .await
    .expect("queued");
    assert_eq!(runs_of(&w.db, ws, "compile").await, 1);
    assert_eq!(runs_of(&w.db, ws, "compile_git").await, 0);
}
