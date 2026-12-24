//! The staff console's LLM cost (`/admin/metrics/llm-usage`) under a bounded
//! grant. Moved from `oxy-app`'s `tests/platform/admin_staff_scope/directories.rs`
//! with the handlers (admin split, PR 1); the fixture is that suite's, included
//! by path so the two cannot drift.

use axum::extract::Query;
use axum::http::StatusCode;
use oxy_api_observability::admin::metrics::{UsageQuery, llm_usage};
use sea_orm::DatabaseConnection;
use serde_json::json;
use uuid::Uuid;

#[path = "../../../../tooling/test-utils/harness/admin_staff_scope_fixture.rs"]
#[allow(dead_code)]
pub(crate) mod fixture;
use fixture::{reply, scope_of, world};

/// One run with one LLM call, in `workspace`, as runs from before the react loop
/// recorded it: input on
/// `llm_start`, none on `llm_end`.
async fn llm_run(db: &DatabaseConnection, workspace: Uuid) {
    let events = [
        ("llm_start", json!({ "prompt_tokens": 100 })),
        (
            "llm_end",
            json!({ "model": "staff-scope-model", "output_tokens": 10 }),
        ),
    ];
    seed_run(db, workspace, &events).await;
}

/// `events` on a fresh analytics run in `workspace`.
async fn seed_run(db: &DatabaseConnection, workspace: Uuid, events: &[(&str, serde_json::Value)]) {
    let id = format!("run-{}", Uuid::new_v4());
    agentic_runtime::crud::runs::insert_run(db, &id, "q", None, "analytics", None, workspace)
        .await
        .expect("seed run");
    for (seq, (kind, payload)) in events.iter().enumerate() {
        agentic_runtime::crud::events::insert_event(db, &id, seq as i64, kind, payload, 0)
            .await
            .expect("seed run event");
    }
}

/// Token totals and the per-org leaderboard are every tenant's spend.
#[tokio::test]
async fn a_bounded_grants_llm_usage_counts_only_its_own_orgs_runs() {
    let w = world().await;
    llm_run(&w.db, w.ws_a).await;
    llm_run(&w.db, w.ws_b).await;
    llm_run(&w.db, w.ws_b).await;
    llm_run(&w.db, w.ws_orphan).await;
    let query = || Query(UsageQuery::default());

    let usage = reply(llm_usage(scope_of(&w.db, &w.bounded).await, query()).await).await;
    assert_eq!(usage.status, StatusCode::OK);
    assert_eq!(
        usage.body["total"]["run_count"], 1,
        "{}",
        usage.body["total"]
    );
    assert_eq!(usage.body["total"]["input_tokens"], 100);
    assert_eq!(
        usage.column(Some("by_org"), "org_id"),
        vec![w.org_a.to_string()],
        "org B's LLM spend is on a bounded grant's leaderboard"
    );

    for (who, actor) in w.everything_readers() {
        let usage = reply(llm_usage(scope_of(&w.db, actor).await, query()).await).await;
        assert_eq!(usage.body["total"]["run_count"], 4, "{who}");
        assert_eq!(usage.column(Some("by_org"), "org_id").len(), 2, "{who}");
    }
}

/// A react run records the provider's input on `llm_end.input_tokens` and a
/// characters/4 estimate on its engine's `llm_start`. Its input is the
/// provider's count alone, never the estimate and never the sum.
#[tokio::test]
async fn a_react_runs_input_is_the_provider_count() {
    let w = world().await;
    let events = [
        ("llm_start", json!({ "prompt_tokens": 9_000 })),
        (
            "llm_end",
            json!({ "model": "staff-scope-model", "output_tokens": 10, "input_tokens": 300 }),
        ),
        (
            "llm_end",
            json!({
                "state": "react_reflect",
                "model": "staff-scope-model",
                "output_tokens": 2,
                "input_tokens": 40,
            }),
        ),
    ];
    seed_run(&w.db, w.ws_a, &events).await;
    let usage = reply(
        llm_usage(
            scope_of(&w.db, &w.bounded).await,
            Query(UsageQuery::default()),
        )
        .await,
    )
    .await;
    assert_eq!(usage.status, StatusCode::OK);
    assert_eq!(
        usage.body["total"]["input_tokens"], 340,
        "{}",
        usage.body["total"]
    );
    assert_eq!(usage.body["total"]["output_tokens"], 12);
}
