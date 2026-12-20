use super::*;

/// Regression test for a live panic observed on the split-fleet `ide` node.
///
/// The Mode 2 LLM SQL-generation fast path (`spec_to_executing` calling
/// `solve_impl` inline right after a failed semantic compile) reaches
/// `ProblemState::Executing` with `solution_source: LlmWithSemanticContext`
/// WITHOUT ever passing through `ProblemState::Solving` — the only place the
/// orchestrator loop populates `run_ctx.spec` (`run_loop.rs`: "Fields are
/// populated by the orchestrator loop after each successful state
/// transition: ... `spec` after Specifying" really means "after Solving").
/// So on the very first execution attempt down this path, `run_ctx.spec` is
/// still `None` — only a later retry through `BackTarget::Solve` populates
/// it. The executing handler used to do
/// `run_ctx.spec.clone().expect("run_ctx.spec must be set for
/// LlmWithSemanticContext path")` on a first-attempt execution failure,
/// which panics for exactly this shape of `RunContext`. It must instead
/// degrade gracefully — the same way the SemanticLayer/Automation/
/// VendorEngine arm already does when its own spec is unavailable — by
/// falling back to `BackTarget::Clarify` via `run_ctx.intent`.
#[tokio::test]
async fn executing_llm_with_semantic_context_failure_does_not_panic_when_spec_unset() {
    let mut solver = make_solver(); // StubConnector always errors on execute_query
    let handlers = build_analytics_handlers();
    let execute_fn = {
        let h = handlers
            .get("executing")
            .expect("executing handler must exist");
        std::sync::Arc::clone(&h.execute)
    };
    let solution = make_sql_solution(SolutionSource::LlmWithSemanticContext, "SELECT 1");
    // spec: None, intent: Some — exactly the RunContext shape the Mode 2 fast
    // path produces on its first attempt down this source.
    let run_ctx = make_run_ctx_with_intent();
    let memory = agentic_core::orchestrator::SessionMemory::new(0);

    let result = execute_fn(
        &mut solver,
        ProblemState::Executing(solution),
        &None,
        &run_ctx,
        &memory,
    )
    .await;

    match result.state_data {
        ProblemState::Diagnosing { back, .. } => {
            assert!(
                matches!(back, BackTarget::Clarify(_, _)),
                "expected BackTarget::Clarify (spec unavailable, fall back via \
                 run_ctx.intent) — got back-target discriminant {:?}",
                std::mem::discriminant(&back)
            );
        }
        other => panic!(
            "expected ProblemState::Diagnosing (graceful fallback, not a panic), got: {:?}",
            std::mem::discriminant(&other)
        ),
    }
}

/// SQL-gen mode disabled — the helper short-circuits to `Disabled` so
/// the executing handler falls through to the normal execute path.
#[tokio::test]
async fn sql_gen_mode_disabled_is_passthrough() {
    let solver = make_solver();
    let solution = make_sql_solution(SolutionSource::SemanticLayer, "SELECT 1");
    let outcome = solver.terminate_with_sql_if_enabled(&solution).await;
    assert!(matches!(
        outcome,
        super::super::executing::SqlGenOutcome::Disabled
    ));
}

/// Semantic-model solutions are pre-validated — SQL-gen mode terminates
/// without running execute or the LIMIT-0 smoke check.
#[tokio::test]
async fn sql_gen_mode_semantic_layer_terminates_directly() {
    let solver = sql_mode_solver_with_ok_connector();
    let solution = make_sql_solution(
        SolutionSource::SemanticLayer,
        "SELECT region, SUM(revenue) FROM orders GROUP BY region",
    );
    let outcome = solver.terminate_with_sql_if_enabled(&solution).await;
    let super::super::executing::SqlGenOutcome::Terminate(ans) = outcome else {
        panic!("expected Terminate");
    };
    assert!(ans.text.contains("SUM(revenue)"));
    assert!(ans.display_blocks.is_empty());
}

/// Verified `.sql` file matches are pre-validated — terminate without
/// smoke-checking.
#[tokio::test]
async fn sql_gen_mode_sql_file_terminates_directly() {
    let solver = sql_mode_solver_with_ok_connector();
    let solution = make_sql_solution(
        SolutionSource::SqlFile {
            file_path: std::path::PathBuf::from("queries/revenue.sql"),
        },
        "SELECT 1",
    );
    let outcome = solver.terminate_with_sql_if_enabled(&solution).await;
    assert!(matches!(
        outcome,
        super::super::executing::SqlGenOutcome::Terminate(_)
    ));
}

/// LLM-generated SQL goes through the LIMIT-0 smoke check. With an
/// always-ok connector, the smoke passes and the mode terminates.
#[tokio::test]
async fn sql_gen_mode_llm_path_runs_smoke_check_and_terminates() {
    let solver = sql_mode_solver_with_ok_connector();
    let solution = make_sql_solution(SolutionSource::LlmWithSemanticContext, "SELECT 1");
    let outcome = solver.terminate_with_sql_if_enabled(&solution).await;
    assert!(matches!(
        outcome,
        super::super::executing::SqlGenOutcome::Terminate(_)
    ));
}

/// LLM-generated SQL whose smoke check fails (stub connector errors)
/// surfaces `SmokeCheckFailed` so the handler can route to Diagnosing.
#[tokio::test]
async fn sql_gen_mode_llm_path_failed_smoke_returns_failure_variant() {
    let solver = make_solver().with_sql_generation_mode(true);
    let solution = make_sql_solution(SolutionSource::LlmWithSemanticContext, "SELECT bogus");
    let outcome = solver.terminate_with_sql_if_enabled(&solution).await;
    let super::super::executing::SqlGenOutcome::SmokeCheckFailed { message, .. } = outcome else {
        panic!("expected SmokeCheckFailed");
    };
    assert!(!message.is_empty());
}

/// Vendor engine paths produce an opaque JSON payload — no portable SQL
/// to write to a cache file. SQL-gen mode rejects them.
#[tokio::test]
async fn sql_gen_mode_vendor_path_is_rejected() {
    let solver = sql_mode_solver_with_ok_connector();
    let solution = AnalyticsSolution {
        payload: SolutionPayload::Sql("ignored".to_string()),
        solution_source: SolutionSource::VendorEngine("omni".to_string()),
        connector_name: "default".to_string(),
        semantic_query: None,
    };
    let outcome = solver.terminate_with_sql_if_enabled(&solution).await;
    let super::super::executing::SqlGenOutcome::IncompatiblePath { reason } = outcome else {
        panic!("expected IncompatiblePath");
    };
    assert!(reason.contains("vendor"));
}

/// Automation delegation produces no SQL until the child automation runs.
/// SQL-gen mode rejects this combination at the executing entry.
#[tokio::test]
async fn sql_gen_mode_automation_path_is_rejected() {
    let solver = sql_mode_solver_with_ok_connector();
    let solution = AnalyticsSolution {
        payload: SolutionPayload::Sql(String::new()),
        solution_source: SolutionSource::Automation {
            file_path: std::path::PathBuf::from("procedures/foo.procedure.yml"),
        },
        connector_name: "default".to_string(),
        semantic_query: None,
    };
    let outcome = solver.terminate_with_sql_if_enabled(&solution).await;
    let super::super::executing::SqlGenOutcome::IncompatiblePath { reason } = outcome else {
        panic!("expected IncompatiblePath");
    };
    assert!(reason.contains("automation"));
}
