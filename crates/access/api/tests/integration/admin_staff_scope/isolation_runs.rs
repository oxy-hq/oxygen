//! `/admin/isolation/{runs,summary}`: the isolated runs, read back with what
//! their executors reported and what the model proxy tallied. Only the isolated
//! kinds, only within the grant's orgs, a failed run's refused calls counted
//! though it has no report, and both reads served by `idx_agentic_runs_isolated`.

use axum::extract::{OriginalUri, Query};
use axum::http::{StatusCode, Uri};
use oxy_api_admin::isolation_runs::{
    RunsQuery, SummaryQuery, list_runs, list_sql, summary, summary_sql,
};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait};
use serde_json::{Value, json};
use uuid::Uuid;

use super::fixture::{Reply, World, reply, scope_of, world};

/// One seeded run: its kind and where, how it ended, the executor's report
/// (none: still running, or failed) and the proxy's tally (none: no token).
struct Seed<'a> {
    kind: &'a str,
    workspace: Uuid,
    org: Option<Uuid>,
    status: &'a str,
    report: Option<Value>,
    error: Option<&'a str>,
    /// (calls, failed calls, output tokens)
    tally: Option<(i64, i64, i64)>,
}

impl<'a> Seed<'a> {
    fn new(kind: &'a str, workspace: Uuid, org: Option<Uuid>, status: &'a str) -> Self {
        Self {
            kind,
            workspace,
            org,
            status,
            report: None,
            error: None,
            tally: None,
        }
    }
    fn report(mut self, acquire_ms: f64) -> Self {
        self.report = Some(report(acquire_ms));
        self
    }
    fn error(mut self, error: &'a str) -> Self {
        self.error = Some(error);
        self
    }
    fn tally(mut self, calls: i64, failed: i64, output: i64) -> Self {
        self.tally = Some((calls, failed, output));
        self
    }
}

async fn run(db: &DatabaseConnection, seed: Seed<'_>) -> String {
    let id = Uuid::new_v4().to_string();
    agentic_runtime::crud::runs::insert_run(
        db,
        &id,
        "isolated",
        None,
        seed.kind,
        None,
        seed.workspace,
    )
    .await
    .expect("seed run");
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_runs SET task_status = $2, task_metadata = $3, error_message = $4 \
         WHERE id = $1",
        [
            id.clone().into(),
            seed.status.into(),
            seed.report.clone().into(),
            seed.error.map(str::to_string).into(),
        ],
    ))
    .await
    .expect("set the run's outcome");
    if let Some((calls, failed, output)) = seed.tally {
        tally(db, &id, &seed, (calls, failed, output)).await;
    }
    id
}

/// The proxy's per-run tally, as `isolation_run_tokens` keeps it.
async fn tally(
    db: &DatabaseConnection,
    run_id: &str,
    seed: &Seed<'_>,
    (calls, failed, output): (i64, i64, i64),
) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO isolation_run_tokens \
           (token_hash, run_id, org_id, workspace_id, expires_at, revoked_at, \
            calls, failed_calls, input_tokens, output_tokens) \
         VALUES (convert_to($1, 'UTF8'), $1, $2, $3, now(), now(), $4, $5, 4, $6)",
        [
            run_id.into(),
            seed.org.expect("a token names its org").into(),
            seed.workspace.into(),
            calls.into(),
            failed.into(),
            output.into(),
        ],
    ))
    .await
    .expect("seed the proxy's tally");
}

/// The executor's report, as `isolation_agent` writes it on `Done`. Its own
/// `model_calls` disagree with the tally on purpose: the tally is what counts.
fn report(acquire_ms: f64) -> Value {
    json!({
        "backend": "kubernetes",
        "env_id": "oxy-txxmr",
        "acquire_ms": acquire_ms,
        "release_ms": 11.4,
        "release_error": null,
        "exit": { "kind": "exited", "code": 0 },
        "stdout_bytes": 2518,
        "model_calls": { "calls": 999, "failed_calls": 999 },
    })
}

async fn runs_as(
    db: &DatabaseConnection,
    user: &oxy_authz::AuthenticatedUser,
    kind: Option<&str>,
    page_size: Option<u64>,
) -> Reply {
    reply(
        list_runs(
            scope_of(db, user).await,
            OriginalUri(Uri::from_static("/api/admin/isolation/runs")),
            Query(RunsQuery {
                kind: kind.map(str::to_string),
                status: None,
                page: None,
                page_size,
            }),
        )
        .await,
    )
    .await
}

async fn summary_as(db: &DatabaseConnection, user: &oxy_authz::AuthenticatedUser) -> Reply {
    reply(summary(scope_of(db, user).await, Query(SummaryQuery { days: None })).await).await
}

fn row(listed: &Reply, id: &str) -> Value {
    listed
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == json!(id))
        .cloned()
        .unwrap_or_else(|| panic!("{id} not listed: {}", listed.body))
}

/// Org A: a done agent run and a probe whose acquire was refused. Org B: a done
/// agent run. Plus an org-less isolated run and a run of another kind.
struct Seeded {
    mine: String,
    refused: String,
    theirs: String,
    platform: String,
    not_isolated: String,
}

async fn seed_list(w: &World) -> Seeded {
    let a = Some(w.org_a);
    let mine = Seed::new("isolation_agent", w.ws_a, a, "done")
        .report(97.4)
        .tally(2, 0, 1049);
    let refused =
        Seed::new("isolation_probe", w.ws_a, a, "failed").error("acquire refused: no warm sandbox");
    let theirs = Seed::new("isolation_agent", w.ws_b, Some(w.org_b), "done").report(80.0);
    Seeded {
        mine: run(&w.db, mine).await,
        refused: run(&w.db, refused).await,
        theirs: run(&w.db, theirs).await,
        platform: run(
            &w.db,
            Seed::new("isolation_agent", w.ws_orphan, None, "done"),
        )
        .await,
        not_isolated: run(&w.db, Seed::new("compile", w.ws_a, a, "done")).await,
    }
}

#[tokio::test]
async fn the_list_reads_isolated_runs_within_reach_with_their_reports() {
    let w = world().await;
    let s = seed_list(&w).await;

    let listed = runs_as(&w.db, &w.bounded, None, None).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    let ids = listed.column(None, "id");
    assert_eq!(ids.len(), 2, "org A's two isolated runs: {ids:?}");
    for leaked in [&s.theirs, &s.platform, &s.not_isolated] {
        assert!(!ids.contains(leaked), "{leaked} leaked: {ids:?}");
    }
    assert_eq!(
        listed.total,
        Some(2),
        "the count is the grant's, not the table's"
    );

    let done = row(&listed, &s.mine);
    assert_eq!(done["kind"], json!("isolation_agent"));
    assert_eq!(done["backend"], json!("kubernetes"));
    assert_eq!(done["env_id"], json!("oxy-txxmr"));
    assert_eq!(done["acquire_ms"], json!(97.4));
    assert_eq!(done["exit_kind"], json!("exited"));
    assert_eq!(done["exit_code"], json!(0));
    assert_eq!(
        done["model_calls"],
        json!(2),
        "the tally, not the report's 999"
    );
    assert_eq!(done["output_tokens"], json!(1049));
    assert!(
        done.get("total_count").is_none(),
        "the window count stays a header"
    );
    let failed = row(&listed, &s.refused);
    assert_eq!(
        failed["error_message"],
        json!("acquire refused: no warm sandbox")
    );
    assert_eq!(failed["acquire_ms"], Value::Null, "no report is not a zero");
    assert_eq!(failed["model_calls"], Value::Null, "no token is not a zero");

    // An all-orgs grant sees every isolated run, the org-less one included, and
    // still never another kind.
    for (who, user) in w.everything_readers() {
        let all = runs_as(&w.db, user, None, None).await.column(None, "id");
        assert_eq!(all.len(), 4, "{who}: {all:?}");
        assert!(!all.contains(&s.not_isolated), "{who}");
    }

    let probes = runs_as(&w.db, &w.unbounded, Some("isolation_probe"), None).await;
    assert_eq!(probes.column(None, "id"), vec![s.refused]);
    let typo = runs_as(&w.db, &w.unbounded, Some("compile"), None).await;
    assert_eq!(typo.status, StatusCode::BAD_REQUEST, "{}", typo.body);

    let first = runs_as(&w.db, &w.unbounded, None, Some(3)).await;
    assert_eq!(first.column(None, "id").len(), 3);
    assert!(first.has_next(), "{}", first.link);
    assert_eq!(first.total, Some(4));
}

/// The finding this pins: the provider refusing calls makes the CLI exit
/// non-zero, so the run fails with no report. Its calls must still count.
#[tokio::test]
async fn a_failed_runs_refused_calls_are_counted_without_a_report() {
    let w = world().await;
    let seed = Seed::new("isolation_agent", w.ws_a, Some(w.org_a), "failed")
        .error("claude exited 1")
        .tally(3, 3, 0);
    let failed = run(&w.db, seed).await;

    let listed = runs_as(&w.db, &w.bounded, None, None).await;
    let r = row(&listed, &failed);
    assert_eq!(r["model_calls"], json!(3));
    assert_eq!(r["failed_model_calls"], json!(3));
    assert_eq!(r["acquire_ms"], Value::Null);

    let s = summary_as(&w.db, &w.bounded).await;
    assert_eq!(s.body["failed"], json!(1));
    assert_eq!(s.body["failed_model_calls"], json!(3), "{}", s.body);
}

#[tokio::test]
async fn the_summary_counts_the_runs_the_grant_reaches() {
    let w = world().await;
    let (a, b) = (Some(w.org_a), Some(w.org_b));
    for acquire in [100.0, 200.0, 300.0] {
        let seed = Seed::new("isolation_agent", w.ws_a, a, "done")
            .report(acquire)
            .tally(2, 1, 10);
        run(&w.db, seed).await;
    }
    run(
        &w.db,
        Seed::new("isolation_probe", w.ws_a, a, "failed").error("refused"),
    )
    .await;
    run(&w.db, Seed::new("isolation_agent", w.ws_a, a, "running")).await;
    let theirs = Seed::new("isolation_agent", w.ws_b, b, "done")
        .report(9_000.0)
        .tally(50, 50, 0);
    run(&w.db, theirs).await;
    run(&w.db, Seed::new("compile", w.ws_a, a, "failed")).await;

    let s = summary_as(&w.db, &w.bounded).await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.body);
    assert_eq!(s.body["days"], json!(7));
    assert_eq!(s.body["runs"], json!(5));
    assert_eq!(s.body["done"], json!(3));
    assert_eq!(s.body["failed"], json!(1));
    assert_eq!(s.body["in_flight"], json!(1));
    assert_eq!(s.body["acquire_p50_ms"], json!(200.0));
    assert_eq!(s.body["acquire_p95_ms"], json!(290.0));
    assert_eq!(s.body["model_calls"], json!(6));
    assert_eq!(s.body["failed_model_calls"], json!(3));
    assert_eq!(s.body["output_tokens"], json!(30));

    let all = summary_as(&w.db, &w.unbounded).await;
    assert_eq!(
        all.body["runs"],
        json!(6),
        "org B's run counts for an all-orgs grant"
    );
    assert_eq!(all.body["model_calls"], json!(56));
}

#[tokio::test]
async fn an_empty_window_is_zero_runs_and_no_acquire_figure() {
    let w = world().await;
    let s = summary_as(&w.db, &w.unbounded).await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.body);
    assert_eq!(s.body["runs"], json!(0));
    assert_eq!(
        s.body["acquire_p50_ms"],
        Value::Null,
        "not measured, never 0 ms"
    );
    assert_eq!(s.body["model_calls"], json!(0));
}

/// With sequential scans priced out, both reads must find
/// `idx_agentic_runs_isolated`: proof the predicate the queries write implies
/// the index's, which a planner on a near-empty table would never show.
#[tokio::test]
async fn both_reads_are_served_by_the_isolated_runs_index() {
    let w = world().await;
    let txn = w.db.begin().await.unwrap();
    txn.execute_unprepared("SET LOCAL enable_seqscan = off")
        .await
        .unwrap();
    let kinds: Vec<String> = vec!["isolation_agent".into()];
    let plans: [(String, Vec<sea_orm::Value>); 2] = [
        (
            format!("EXPLAIN {}", list_sql("")),
            vec![kinds.into(), "".into(), 50i64.into(), 0i64.into()],
        ),
        (format!("EXPLAIN {}", summary_sql("")), vec![7i32.into()]),
    ];
    for (sql, values) in plans {
        let lines = txn
            .query_all_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                sql,
                values,
            ))
            .await
            .unwrap();
        let plan: Vec<String> = lines
            .iter()
            .map(|r| r.try_get::<String>("", "QUERY PLAN").unwrap())
            .collect();
        assert!(
            plan.iter().any(|l| l.contains("idx_agentic_runs_isolated")),
            "{}",
            plan.join("\n")
        );
    }
}
