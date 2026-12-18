//! The sandbox's and custom apps' model spend (`workspace_llm_usage_daily`,
//! `app_llm_usage_daily`) in the staff console's LLM cost, fenced by org.

use axum::extract::Query;
use axum::http::StatusCode;
use oxy_api_observability::admin::metrics::{UsageQuery, llm_usage};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

// The fixture module the sibling `admin_staff_scope_llm_usage` already loads:
// a second `#[path]` include is "loaded as a module multiple times".
use crate::admin_staff_scope_llm_usage::fixture::{reply, scope_of, world};

async fn exec(db: &DatabaseConnection, sql: &str, values: Vec<sea_orm::Value>) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .await
    .expect("seed");
}

/// A sandbox row in `workspace`: 1M in, 1M out, 3 calls today.
async fn sandbox_row(db: &DatabaseConnection, workspace: Uuid) {
    exec(
        db,
        "INSERT INTO workspace_llm_usage_daily (workspace_id, source, model, day, calls, \
         failed_calls, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, \
         last_called_at) VALUES ($1, 'isolation_agent', 'claude-sonnet-4-6', CURRENT_DATE, 3, 0, \
         1000000, 1000000, 0, 0, now())",
        vec![workspace.into()],
    )
    .await;
}

/// An app of `org` with one function's row: 1M in, 0 out, 2 calls today.
async fn app_row(db: &DatabaseConnection, org: Uuid, project: Uuid) {
    let app = Uuid::new_v4();
    exec(
        db,
        "INSERT INTO apps (id, slug, name, org_id, project_id, branch, source_repo, status, \
         source_type, source_config, created_at, updated_at) \
         VALUES ($1, $2, 'app', $3, $4, 'main', 'acme/app', 'active', 's3', '{}'::jsonb, now(), now())",
        vec![
            app.into(),
            format!("app-{app}").into(),
            org.into(),
            project.into(),
        ],
    )
    .await;
    exec(
        db,
        "INSERT INTO app_llm_usage_daily (app_id, function_name, environment, model, day, calls, \
         failed_calls, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, \
         last_called_at) VALUES ($1, 'f', 'production', 'claude-sonnet-4-6', CURRENT_DATE, 2, 0, \
         1000000, 0, 0, 0, now())",
        vec![app.into()],
    )
    .await;
}

/// A bounded grant to org A sees org A's sandbox and app spend and none of org
/// B's; an unbounded reader sees both. No run exists, so `run_count` is 0.
#[tokio::test]
async fn sandbox_and_app_spend_is_counted_and_fenced_by_org() {
    let w = world().await;
    sandbox_row(&w.db, w.ws_a).await;
    app_row(&w.db, w.org_a, w.ws_a).await;
    sandbox_row(&w.db, w.ws_b).await;
    app_row(&w.db, w.org_b, w.ws_b).await;
    let query = || Query(UsageQuery::default());

    let usage = reply(llm_usage(scope_of(&w.db, &w.bounded).await, query()).await).await;
    assert_eq!(usage.status, StatusCode::OK);
    // Org A: sandbox $3 + $15, app $3.
    assert_eq!(
        usage.body["total"]["platform_calls"], 5,
        "{}",
        usage.body["total"]
    );
    assert_eq!(usage.body["total"]["run_count"], 0, "calls are not runs");
    let cost = usage.body["total"]["cost_usd"].as_f64().expect("cost");
    assert!((cost - 21.0).abs() < 1e-6, "{cost}");
    assert_eq!(
        usage.column(Some("by_org"), "org_id"),
        vec![w.org_a.to_string()],
        "org B's sandbox and app spend is on a bounded grant's leaderboard"
    );

    for (who, actor) in w.everything_readers() {
        let usage = reply(llm_usage(scope_of(&w.db, actor).await, query()).await).await;
        assert_eq!(usage.body["total"]["platform_calls"], 10, "{who}");
        assert_eq!(usage.column(Some("by_org"), "org_id").len(), 2, "{who}");
    }
}
