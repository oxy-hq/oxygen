//! The run-usage report (`llm_usage_for_run` / `llm_usage_for_runs`) reads
//! a run's input tokens from wherever its emitter put them, and never from
//! both places at once.
//!
//! - Runs from before the react loop hold a prompt estimate on
//!   `llm_start.prompt_tokens` and `llm_end.input_tokens: 0`.
//! - The react driver reports the provider's uncached input on
//!   `llm_end.input_tokens`; its engine also emits an `llm_start` with a
//!   characters/4 estimate, which must not be added on top. A quiet memory
//!   reflection writes its `llm_end` alone, and it counts.
//!
//! Run:
//!   cargo nextest run -p agentic-runtime --test integration -E 'test(llm_usage_test)'

use agentic_runtime::crud;
use sea_orm::DatabaseConnection;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::db_support::test_db;

fn llm_end(state: &str, input_tokens: Option<i64>, output_tokens: i64) -> (&'static str, Value) {
    let mut p = json!({
        "state": state,
        "output_tokens": output_tokens,
        "cache_creation_input_tokens": 0,
        "cache_read_input_tokens": 0,
        "duration_ms": 10,
        "model": "claude-sonnet-4-6",
    });
    if let Some(n) = input_tokens {
        p["input_tokens"] = json!(n);
    }
    ("llm_end", p)
}

fn llm_start(state: &str, prompt_tokens: i64) -> (&'static str, Value) {
    (
        "llm_start",
        json!({ "state": state, "prompt_tokens": prompt_tokens }),
    )
}

async fn seed(db: &DatabaseConnection, events: &[(&'static str, Value)]) -> String {
    let run_id = format!("llm-usage-{}", Uuid::new_v4());
    crud::insert_run(db, &run_id, "q", None, "analytics", None, Uuid::new_v4())
        .await
        .expect("insert_run");
    for (seq, (event_type, payload)) in events.iter().enumerate() {
        crud::insert_event(db, &run_id, seq as i64, event_type, payload, 0)
            .await
            .expect("insert_event");
    }
    run_id
}

/// Asserts both readers agree on `(input, output, calls)` for `run_id`.
async fn assert_usage(db: &DatabaseConnection, run_id: &str, want: (i64, i64, i64), shape: &str) {
    let one = crud::llm_usage_for_run(db, run_id)
        .await
        .expect("llm_usage_for_run")
        .unwrap_or_else(|| panic!("{shape}: no usage"));
    assert_eq!(
        (one.input_tokens, one.output_tokens, one.call_count),
        want,
        "{shape}: llm_usage_for_run"
    );
    let many = crud::llm_usage_for_runs(db, &[run_id.to_string()])
        .await
        .expect("llm_usage_for_runs");
    let row = many
        .get(run_id)
        .unwrap_or_else(|| panic!("{shape}: no batched usage"));
    assert_eq!(
        (row.input_tokens, row.output_tokens, row.call_count),
        want,
        "{shape}: llm_usage_for_runs"
    );
}

/// The shape a served react run persists: one engine `llm_start` estimate per
/// turn, the driver's `llm_end` with the provider's input, and a quiet
/// reflection's lone `llm_end`. Input is the `llm_end` sum, reflection
/// included, and none of the estimate.
#[tokio::test]
async fn react_run_counts_the_provider_input_once() {
    let Some(db) = test_db().await else { return };
    let run = seed(
        &db,
        &[
            llm_start("react", 9_000),
            llm_end("react", Some(1_200), 80),
            llm_start("react", 9_500),
            llm_end("react", Some(300), 40),
            llm_end("react_reflect", Some(50), 5),
        ],
    )
    .await;
    assert_usage(&db, &run, (1_550, 125, 3), "react").await;
}

/// React rows with no `llm_start` at all still report their input.
#[tokio::test]
async fn react_run_without_llm_start_reports_input() {
    let Some(db) = test_db().await else { return };
    let run = seed(
        &db,
        &[
            llm_end("react", Some(700), 30),
            llm_end("react", Some(200), 20),
        ],
    )
    .await;
    assert_usage(&db, &run, (900, 50, 2), "react without llm_start").await;
}

/// Runs from before the react loop: input is on `llm_start.prompt_tokens`; `llm_end` reports
/// 0, or (rows from before the field existed) no `input_tokens` key at all.
#[tokio::test]
async fn fsm_run_counts_the_llm_start_estimate() {
    let Some(db) = test_db().await else { return };
    let run = seed(
        &db,
        &[
            llm_start("solving", 400),
            llm_end("solving", Some(0), 60),
            llm_start("interpreting", 250),
            llm_end("interpreting", None, 15),
        ],
    )
    .await;
    assert_usage(&db, &run, (650, 75, 2), "fsm").await;
}

/// Both shapes in one batched call: the rule is per run, so one run's
/// provider input never decides another's.
#[tokio::test]
async fn batched_usage_decides_each_run_on_its_own() {
    let Some(db) = test_db().await else { return };
    let react = seed(
        &db,
        &[llm_start("react", 5_000), llm_end("react", Some(100), 1)],
    )
    .await;
    let fsm = seed(
        &db,
        &[llm_start("solving", 70), llm_end("solving", Some(0), 1)],
    )
    .await;
    let rows = crud::llm_usage_for_runs(&db, &[react.clone(), fsm.clone()])
        .await
        .expect("llm_usage_for_runs");
    assert_eq!(rows[&react].input_tokens, 100);
    assert_eq!(rows[&fsm].input_tokens, 70);
}
