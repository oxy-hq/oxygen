use super::*;

// ── NeedsUserInput → always fatal ─────────────────────────────────────────

#[tokio::test]
async fn diagnose_needs_user_input_is_fatal() {
    let mut s = make_solver();
    let err = AnalyticsError::NeedsUserInput {
        prompt: "Which table?".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Clarify(make_intent(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Err(AnalyticsError::NeedsUserInput { .. })
    ));
}

// ── AmbiguousColumn → Clarifying ─────────────────────────────────────────

#[tokio::test]
async fn diagnose_ambiguous_column_with_clarify_back() {
    let mut s = make_solver();
    let err = AnalyticsError::AmbiguousColumn {
        column: "customer_id".into(),
        tables: vec!["orders".into(), "customers".into()],
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Clarify(make_intent(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Ok(ProblemState::Clarifying(_))
    ));
}

#[tokio::test]
async fn diagnose_ambiguous_column_with_specify_back() {
    let mut s = make_solver();
    let err = AnalyticsError::AmbiguousColumn {
        column: "customer_id".into(),
        tables: vec!["orders".into(), "customers".into()],
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Specify(make_intent(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Ok(ProblemState::Clarifying(_))
    ));
}

#[tokio::test]
async fn diagnose_ambiguous_column_with_solve_back_uses_ctx_intent() {
    let mut s = make_solver();
    let err = AnalyticsError::AmbiguousColumn {
        column: "customer_id".into(),
        tables: vec!["orders".into(), "customers".into()],
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Solve(make_spec(), Default::default()),
            &make_run_ctx_with_intent()
        )
        .await,
        Ok(ProblemState::Clarifying(_))
    ));
}

#[tokio::test]
async fn diagnose_ambiguous_column_with_execute_back_is_fatal() {
    let mut s = make_solver();
    let err = AnalyticsError::AmbiguousColumn {
        column: "x".into(),
        tables: vec!["a".into(), "b".into()],
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Execute(make_solution(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Err(AnalyticsError::AmbiguousColumn { .. })
    ));
}

// ── UnresolvedMetric → Specifying ─────────────────────────────────────────

#[tokio::test]
async fn diagnose_unresolved_metric_with_specify_back() {
    let mut s = make_solver();
    let err = AnalyticsError::UnresolvedMetric {
        metric: "revenue".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Specify(make_intent(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Ok(ProblemState::Specifying(_))
    ));
}

#[tokio::test]
async fn diagnose_unresolved_metric_with_solve_back_uses_ctx_intent() {
    let mut s = make_solver();
    let err = AnalyticsError::UnresolvedMetric {
        metric: "revenue".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Solve(make_spec(), Default::default()),
            &make_run_ctx_with_intent()
        )
        .await,
        Ok(ProblemState::Specifying(_))
    ));
}

#[tokio::test]
async fn diagnose_unresolved_metric_with_execute_back_is_fatal() {
    let mut s = make_solver();
    let err = AnalyticsError::UnresolvedMetric {
        metric: "revenue".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Execute(make_solution(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Err(AnalyticsError::UnresolvedMetric { .. })
    ));
}

// ── SyntaxError ───────────────────────────────────────────────────────────

#[tokio::test]
async fn diagnose_syntax_error_with_solve_back() {
    let mut s = make_solver();
    let err = AnalyticsError::SyntaxError {
        query: "SELECT * FORM orders".into(),
        message: "unexpected token".into(),
    };
    // Solving is absorbed into specifying — BackTarget::Solve routes to Specifying.
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Solve(make_spec(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Ok(ProblemState::Specifying(_))
    ));
}

#[tokio::test]
async fn diagnose_syntax_error_with_specify_back() {
    let mut s = make_solver();
    let err = AnalyticsError::SyntaxError {
        query: "bad sql".into(),
        message: "parse error".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Specify(make_intent(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Ok(ProblemState::Specifying(_))
    ));
}

#[tokio::test]
async fn diagnose_syntax_error_with_execute_back_is_fatal() {
    let mut s = make_solver();
    let err = AnalyticsError::SyntaxError {
        query: "bad".into(),
        message: "error".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Execute(make_solution(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Err(AnalyticsError::SyntaxError { .. })
    ));
}

// ── EmptyResults → Specifying ─────────────────────────────────────────────

#[tokio::test]
async fn diagnose_empty_results_with_solve_back() {
    let mut s = make_solver();
    let err = AnalyticsError::EmptyResults {
        query: "SELECT …".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Solve(make_spec(), Default::default()),
            &make_run_ctx_with_intent()
        )
        .await,
        Ok(ProblemState::Specifying(_))
    ));
}

#[tokio::test]
async fn diagnose_empty_results_with_clarify_back() {
    let mut s = make_solver();
    let err = AnalyticsError::EmptyResults {
        query: "SELECT …".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Clarify(make_intent(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Ok(ProblemState::Specifying(_))
    ));
}

#[tokio::test]
async fn diagnose_empty_results_with_execute_back_is_fatal() {
    let mut s = make_solver();
    let err = AnalyticsError::EmptyResults {
        query: "SELECT …".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Execute(make_solution(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Err(AnalyticsError::EmptyResults { .. })
    ));
}

// ── ShapeMismatch ─────────────────────────────────────────────────────────

#[tokio::test]
async fn diagnose_shape_mismatch_with_solve_back() {
    let mut s = make_solver();
    let err = AnalyticsError::ShapeMismatch {
        expected: ResultShape::Scalar,
        actual: ResultShape::Series,
    };
    // Solving is absorbed into specifying — BackTarget::Solve routes to Specifying.
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Solve(make_spec(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Ok(ProblemState::Specifying(_))
    ));
}

#[tokio::test]
async fn diagnose_shape_mismatch_with_specify_back() {
    let mut s = make_solver();
    let err = AnalyticsError::ShapeMismatch {
        expected: ResultShape::Scalar,
        actual: ResultShape::Series,
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Specify(make_intent(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Ok(ProblemState::Specifying(_))
    ));
}

#[tokio::test]
async fn diagnose_shape_mismatch_with_execute_back_is_fatal() {
    let mut s = make_solver();
    let err = AnalyticsError::ShapeMismatch {
        expected: ResultShape::Scalar,
        actual: ResultShape::Series,
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Execute(make_solution(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Err(AnalyticsError::ShapeMismatch { .. })
    ));
}

// ── ValueAnomaly → Interpreting ───────────────────────────────────────────

#[tokio::test]
async fn diagnose_value_anomaly_with_interpret_back() {
    let mut s = make_solver();
    let err = AnalyticsError::ValueAnomaly {
        column: "revenue".into(),
        value: "999999".into(),
        reason: "outlier".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Interpret(make_result(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Ok(ProblemState::Interpreting(_))
    ));
}

#[tokio::test]
async fn diagnose_value_anomaly_with_execute_back_is_fatal() {
    let mut s = make_solver();
    let err = AnalyticsError::ValueAnomaly {
        column: "revenue".into(),
        value: "NaN".into(),
        reason: "nan detected".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Execute(make_solution(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Err(AnalyticsError::ValueAnomaly { .. })
    ));
}

#[tokio::test]
async fn diagnose_value_anomaly_with_solve_back_is_fatal() {
    let mut s = make_solver();
    let err = AnalyticsError::ValueAnomaly {
        column: "revenue".into(),
        value: "Inf".into(),
        reason: "infinite".into(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Solve(make_spec(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Err(AnalyticsError::ValueAnomaly { .. })
    ));
}
