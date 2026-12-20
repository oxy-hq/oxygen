use super::*;

// -- Suspension: interpret_impl MaxToolRounds -----------------------------

/// `interpret_impl` must suspend with `suspension_type = "max_tool_rounds"`
/// when all tool rounds are consumed, instead of propagating a generic error.
///
/// Bug: before the fix, the `.map_err` in `interpret_impl` swallowed
/// `MaxToolRoundsReached` and returned a plain error; the user was never
/// asked whether they want to continue with more rounds.
#[tokio::test]
async fn interpret_impl_max_tool_rounds_stores_suspension_data() {
    let captured = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    // max_rounds defaults to 5 for interpreting; provide 6 rounds of
    // tool calls so the limit is hit on round index 5.
    let rounds: Vec<Vec<crate::llm::Chunk>> = (0..=5)
        .map(|i| chunks_tool_call(&format!("tc{i}"), "render_chart"))
        .collect();
    let provider = ScriptedProvider::new(rounds, captured);
    let mut solver = make_solver_with_provider(provider);

    let result = make_result();
    let outcome = solver
        .interpret_impl("What is revenue?", &[], result, &[], None)
        .await;

    assert!(
        matches!(
            outcome,
            Err((
                AnalyticsError::NeedsUserInput { .. },
                BackTarget::Suspend { .. }
            ))
        ),
        "interpret_impl must suspend on MaxToolRoundsReached"
    );

    let sd = solver
        .suspension_data
        .take()
        .expect("suspension_data must be set");
    assert_eq!(sd.from_state, "interpreting");
    assert_eq!(
        sd.stage_data["suspension_type"].as_str(),
        Some("max_tool_rounds"),
        "stage_data must tag suspension_type"
    );
    assert!(
        sd.stage_data["extra_rounds"].as_u64().is_some(),
        "extra_rounds must be stored"
    );
    assert!(
        sd.stage_data["conversation_history"].is_array(),
        "conversation_history must be stored for resume"
    );
}

// -- Suspension: specify_impl MaxTokens -----------------------------------

/// `specify_impl` must suspend with `suspension_type = "max_tokens"` and
/// store the intent so that resume can re-enter `ProblemState::Specifying`.
#[tokio::test]
async fn specify_impl_max_tokens_stores_suspension_data() {
    let captured = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let provider =
        ScriptedProvider::new(vec![chunks_text_then_max_tokens("partial spec")], captured);
    let mut solver = make_solver_with_provider(provider);

    let intent = make_intent();
    let result = solver.specify_impl(intent, None).await;

    assert!(
        matches!(
            result,
            Err((
                AnalyticsError::NeedsUserInput { .. },
                BackTarget::Suspend { .. }
            ))
        ),
        "specify_impl must suspend on MaxTokensReached"
    );

    let sd = solver.suspension_data.take().expect("must have suspension");
    assert_eq!(sd.from_state, "specifying");
    assert_eq!(
        sd.stage_data["suspension_type"].as_str(),
        Some("max_tokens")
    );
    assert!(
        sd.stage_data["intent"].is_object(),
        "intent must be stored for resume routing"
    );
    let doubled = sd.stage_data["max_tokens_override"].as_u64().unwrap_or(0);
    assert_eq!(doubled, 8192, "must double DEFAULT_MAX_TOKENS (4096→8192)");
}

// -- Suspension: solve_impl MaxTokens ------------------------------------

/// `solve_impl` must suspend with `suspension_type = "max_tokens"` and
/// store the QuerySpec so that resume can re-enter `ProblemState::Solving`.
#[tokio::test]
async fn solve_impl_max_tokens_stores_suspension_data() {
    let captured = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let provider =
        ScriptedProvider::new(vec![chunks_text_then_max_tokens("partial sql")], captured);
    let mut solver = make_solver_with_provider(provider);

    let spec = make_spec();
    let result = solver.solve_impl(spec, None).await;

    assert!(
        matches!(
            result,
            Err((
                AnalyticsError::NeedsUserInput { .. },
                BackTarget::Suspend { .. }
            ))
        ),
        "solve_impl must suspend on MaxTokensReached"
    );

    let sd = solver.suspension_data.take().expect("must have suspension");
    assert_eq!(sd.from_state, "solving");
    assert_eq!(
        sd.stage_data["suspension_type"].as_str(),
        Some("max_tokens")
    );
    assert!(
        sd.stage_data["spec"].is_object(),
        "QuerySpec must be stored for resume routing"
    );
}

// -- Resume routing: problem_state_from_resume ----------------------------

/// Resuming from a "solving" suspension now routes to `ProblemState::Specifying`
/// (solving is absorbed into specifying).
#[test]
fn problem_state_from_resume_solving_reconstructs_as_specifying() {
    use crate::solver::resuming::problem_state_from_resume;
    use agentic_core::human_input::SuspendedRunData;

    let spec = make_spec();
    let spec_value = serde_json::to_value(&spec).expect("QuerySpec must serialize");
    let data = SuspendedRunData {
        from_state: "solving".to_string(),
        original_input: "test question".to_string(),
        trace_id: String::new(),
        stage_data: serde_json::json!({
            "spec": spec_value,
            "conversation_history": [],
            "suspension_type": "max_tokens",
        }),
        question: "Continue?".to_string(),
        suggestions: vec![],
    };

    let state = problem_state_from_resume(&data, None);
    match state {
        ProblemState::Specifying(recovered_intent) => {
            assert_eq!(recovered_intent.raw_question, spec.intent.raw_question);
        }
        _other => panic!("expected ProblemState::Specifying, got a different variant"),
    }
}

#[test]
fn problem_state_from_resume_solving_bad_spec_falls_back_to_clarifying() {
    use crate::solver::resuming::problem_state_from_resume;
    use agentic_core::human_input::SuspendedRunData;

    let data = SuspendedRunData {
        from_state: "solving".to_string(),
        original_input: "original question".to_string(),
        trace_id: String::new(),
        stage_data: serde_json::json!({ "spec": "not-an-object" }),
        question: String::new(),
        suggestions: vec![],
    };

    let state = problem_state_from_resume(&data, None);
    assert!(
        matches!(state, ProblemState::Clarifying(_)),
        "corrupt spec must fall back to Clarifying"
    );
}

// ── Resume after builder delegation ────────────────────────────────────────

/// After builder delegation completes (success or failure), the pipeline
/// resumes into Clarifying with a fresh intent so triage re-runs against
/// the (potentially updated) catalog.
#[test]
fn resume_from_builder_delegation_re_enters_clarifying() {
    use crate::solver::resuming::problem_state_from_resume;
    use agentic_core::human_input::SuspendedRunData;

    let data = SuspendedRunData {
        from_state: "clarifying".to_string(),
        original_input: "what is revenue per customer?".to_string(),
        trace_id: "trace-123".to_string(),
        stage_data: serde_json::json!({}),
        question: "Create missing measure revenue_per_customer".to_string(),
        suggestions: vec![],
    };

    let state = problem_state_from_resume(&data, Some("done"));
    match state {
        ProblemState::Clarifying(intent) => {
            assert_eq!(intent.raw_question, "what is revenue per customer?");
            // Must have zero confidence to force full re-triage
            assert_eq!(intent.semantic_confidence, 0.0);
        }
        _ => panic!("expected ProblemState::Clarifying after builder delegation resume"),
    }
}
