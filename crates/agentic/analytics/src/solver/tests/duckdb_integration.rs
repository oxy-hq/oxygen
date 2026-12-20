use super::*;
use agentic_core::back_target::BackTarget;
use agentic_core::connector::ResultSummary;
use agentic_core::state::ProblemState;
use agentic_core::{RunContext, SessionMemory};
use duckdb::Connection;

struct RawDuckDbConnector(std::sync::Mutex<Connection>);

#[async_trait]
impl DatabaseConnector for RawDuckDbConnector {
    async fn execute_query(
        &self,
        sql: &str,
        limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        let conn = self.0.lock().unwrap();
        conn.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE _agentic_tmp AS ({sql})"
        ))
        .map_err(|e| ConnectorError::query_failed(sql.to_string(), e.to_string()))?;

        let total: u64 = conn
            .query_row("SELECT COUNT(*) FROM _agentic_tmp", [], |r| r.get(0))
            .map_err(|e| ConnectorError::Other(e.to_string()))?;

        let mut stmt = conn
            .prepare(&format!("SELECT * FROM _agentic_tmp LIMIT {limit}"))
            .map_err(|e| ConnectorError::Other(e.to_string()))?;

        let col_names: Vec<String> = stmt.column_names();
        let n_cols = col_names.len();
        let rows: Vec<agentic_core::result::QueryRow> = stmt
            .query_map([], |row: &duckdb::Row<'_>| {
                let cells = (0..n_cols)
                    .map(
                        |i| -> Result<agentic_core::result::CellValue, duckdb::Error> {
                            let v: duckdb::types::Value = row.get(i)?;
                            Ok(agentic_core::result::CellValue::Text(format!("{v:?}")))
                        },
                    )
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(agentic_core::result::QueryRow(cells))
            })
            .map_err(|e| ConnectorError::Other(e.to_string()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| ConnectorError::Other(e.to_string()))?;

        let _ = conn.execute_batch("DROP TABLE IF EXISTS _agentic_tmp");

        Ok(ExecutionResult {
            result: agentic_core::result::QueryResult {
                columns: col_names,
                rows,
                total_row_count: total,
                truncated: total > limit,
            },
            summary: ResultSummary {
                row_count: total,
                columns: vec![],
            },
        })
    }
}

fn make_duckdb_connector() -> RawDuckDbConnector {
    let conn = Connection::open_in_memory().unwrap();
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
    RawDuckDbConnector(std::sync::Mutex::new(conn))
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
    let result = solver.execute(solution).await;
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
        Arc::clone(&h.execute)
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
