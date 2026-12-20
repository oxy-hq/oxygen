use super::*;

// should_skip tests removed — solving is absorbed into specifying.

// ── Automation path ──────────────────────────────────────────────────────

#[tokio::test]
async fn specify_impl_short_circuits_when_selected_automation_is_set() {
    let mut s = make_solver();
    let file_path = std::path::PathBuf::from("workflows/monthly_sales.procedure.yml");
    let intent = AnalyticsIntent {
        selected_automation: Some(file_path.clone()),
        ..make_intent()
    };

    let result = s.specify_impl(intent, None).await;

    let specs = result
        .map_err(|(e, _)| e)
        .expect("specify_impl must succeed when selected_automation is set");
    assert_eq!(specs.len(), 1, "must return exactly one spec");
    assert_eq!(
        specs[0].solution_source,
        SolutionSource::Automation {
            file_path: file_path.clone()
        },
        "spec must carry SolutionSource::Automation with the selected path",
    );
    assert!(
        specs[0].resolved_metrics.is_empty(),
        "short-circuit spec must have no resolved metrics (LLM was not called)",
    );
}

/// Regression: `build_specifying_handler` unconditionally overwrites
/// `solution_source` to `LlmWithSemanticContext` after `specify_impl` returns,
/// even when `specify_impl` short-circuited with `SolutionSource::Automation`.
///
/// This means that even when `intent.selected_automation` is set, the spec
/// forwarded to the Solving stage has the wrong `solution_source`, causing
/// `should_skip` to miss the automation path and `SpecResolved` to emit `"Llm"`.
#[tokio::test]
async fn specifying_handler_preserves_automation_solution_source_when_selected_automation_is_set() {
    let file_path = std::path::PathBuf::from("workflows/monthly_sales.procedure.yml");
    let intent = AnalyticsIntent {
        selected_automation: Some(file_path.clone()),
        ..make_intent()
    };

    let mut solver = make_solver();
    let handlers = build_analytics_handlers();
    let execute_fn = {
        let h = handlers
            .get("specifying")
            .expect("specifying handler must exist");
        std::sync::Arc::clone(&h.execute)
    };
    let run_ctx = make_run_ctx();
    let memory = agentic_core::orchestrator::SessionMemory::new(0);

    let result = execute_fn(
        &mut solver,
        ProblemState::Specifying(intent),
        &None,
        &run_ctx,
        &memory,
    )
    .await;

    // Specifying handler now transitions directly to Executing for automations.
    match result.state_data {
        ProblemState::Executing(solution) => {
            assert_eq!(
                solution.solution_source,
                SolutionSource::Automation {
                    file_path: file_path.clone()
                },
                "specifying handler must preserve SolutionSource::Automation when \
                 selected_automation is set — got {:?} instead",
                solution.solution_source,
            );
        }
        other => panic!(
            "expected ProblemState::Executing, got: {:?}",
            std::mem::discriminant(&other)
        ),
    }
}
