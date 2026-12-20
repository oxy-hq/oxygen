//! DuckDB binder-error back-edge regression: SQL the engine rejects must come
//! back from `execute` as a `SyntaxError`, and the executing handler must turn
//! that into a retry through Solving instead of a fatal error.
//!
//! Runs on the production `DuckDbConnector`, so the error is the one a served
//! run sees. `agentic-connector` is a dev-dependency here, never a normal one.

use super::*;
use agentic_connector::{DuckDbConnection, DuckDbConnector};
use agentic_core::{RunContext, SessionMemory};

fn make_duckdb_connector() -> DuckDbConnector {
    let conn = DuckDbConnection::open_in_memory().unwrap();
    conn.execute_batch(
        r#"
            CREATE TABLE strength (
                "Date"       TIMESTAMP,
                "Start Time" VARCHAR,
                "Exercise"   VARCHAR
            );
            INSERT INTO strength VALUES
                (TIMESTAMP '2025-01-01 00:00:00', '07:30',  'Squat'),
                (TIMESTAMP '2025-01-02 00:00:00', NULL,     'Press'),
                (TIMESTAMP '2025-01-03 00:00:00', '08:00',  'Row');
            "#,
    )
    .unwrap();
    DuckDbConnector::new(conn)
}

const BINDER_ERROR_SQL: &str = r#"
WITH strength_sessions AS (
  SELECT
"Date" AS activity_date,
COUNT(DISTINCT COALESCE("Start Time", CAST("Date" AS TIMESTAMP))) AS session_count
  FROM strength
  WHERE "Date" >= CURRENT_DATE - INTERVAL '8 weeks'
  GROUP BY "Date"
)
SELECT activity_date, 'strength_session_count' AS metric, session_count
FROM strength_sessions
ORDER BY activity_date ASC
"#;

#[tokio::test]
async fn execute_method_returns_syntax_error_with_execute_back_target() {
    let mut solver = AnalyticsSolver::new(
        LlmClient::new("dummy").into(),
        SemanticCatalog::empty(),
        Box::new(make_duckdb_connector()),
    );
    let solution = AnalyticsSolution {
        payload: SolutionPayload::Sql(BINDER_ERROR_SQL.to_string()),
        solution_source: SolutionSource::LlmWithSemanticContext,
        connector_name: "default".to_string(),
        semantic_query: None,
    };
    let result = solver
        .execute(solution, &make_run_ctx(), &SessionMemory::new(0))
        .await;
    assert!(
        matches!(
            result,
            Err((
                AnalyticsError::SyntaxError { .. },
                BackTarget::Execute(_, _)
            ))
        ),
        "execute() must return SyntaxError with BackTarget::Execute for a DuckDB binder error",
    );
}

#[tokio::test]
async fn execute_handler_routes_binder_error_to_solving_not_fatal() {
    let mut solver = AnalyticsSolver::new(
        LlmClient::new("dummy").into(),
        SemanticCatalog::empty(),
        Box::new(make_duckdb_connector()),
    );
    let spec = make_spec();
    let solution = AnalyticsSolution {
        payload: SolutionPayload::Sql(BINDER_ERROR_SQL.to_string()),
        solution_source: SolutionSource::LlmWithSemanticContext,
        connector_name: "default".to_string(),
        semantic_query: None,
    };
    let handlers = build_analytics_handlers();
    let execute_fn = {
        let h = handlers
            .get("executing")
            .expect("executing handler must exist");
        std::sync::Arc::clone(&h.execute)
    };
    let run_ctx = RunContext {
        intent: Some(make_intent()),
        spec: Some(spec),
        retry_ctx: None,
    };
    let memory = SessionMemory::new(0);
    let result = execute_fn(
        &mut solver,
        ProblemState::Executing(solution),
        &None,
        &run_ctx,
        &memory,
    )
    .await;
    assert!(
        matches!(result.errors, Some(ref e) if e.is_empty()),
        "execute handler must use the empty-sentinel Diagnosing path on DB error",
    );
    match result.state_data {
        ProblemState::Diagnosing { error, back } => {
            assert!(
                matches!(error, AnalyticsError::SyntaxError { .. }),
                "error must be SyntaxError, got: {error:?}",
            );
            assert!(
                matches!(back, BackTarget::Solve(_, _)),
                "back must be BackTarget::Solve so diagnose can route to Solving",
            );
        }
        _other => panic!("execute handler must produce Diagnosing on DB error"),
    }
}
