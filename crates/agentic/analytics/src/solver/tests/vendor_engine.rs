use super::*;

// should_skip tests for vendor engine removed — solving is absorbed into specifying.

#[test]
fn solver_with_no_engine_has_none_engine_field() {
    let s = make_solver();
    assert!(
        s.engine.is_none(),
        "default solver must not have an engine set"
    );
}

// Test 9: execute_solution dispatches Vendor payload to the engine, not the SQL connector.
#[tokio::test]
async fn execute_solution_vendor_payload_dispatched_to_engine() {
    let mut s = AnalyticsSolver::new(
        LlmClient::new("dummy").into(),
        SemanticCatalog::empty(),
        Box::new(StubConnector),
    )
    .with_engine(std::sync::Arc::new(OkEngine));

    let vq = crate::engine::VendorQuery {
        payload: serde_json::json!({ "measures": ["orders.revenue"] }),
    };
    let solution = AnalyticsSolution {
        payload: SolutionPayload::Vendor(vq),
        solution_source: SolutionSource::VendorEngine("test_vendor".to_string()),
        connector_name: "default".to_string(),
        semantic_query: None,
    };

    let result = s
        .execute_solution(solution)
        .await
        .map_err(|(e, _)| e)
        .expect("execute should succeed");
    let primary = result.primary();
    assert_eq!(primary.data.columns, vec!["n"]);
    assert_eq!(primary.data.total_row_count, 1);
}

// Test that a Vendor payload error maps to AnalyticsError::VendorError.
#[tokio::test]
async fn execute_solution_vendor_api_error_maps_to_vendor_error() {
    struct ErrorEngine;
    #[async_trait]
    impl crate::engine::SemanticEngine for ErrorEngine {
        fn vendor_name(&self) -> &str {
            "error_vendor"
        }
        fn translate(
            &self,
            _: &crate::engine::TranslationContext,
            _: &AnalyticsIntent,
        ) -> Result<crate::engine::VendorQuery, crate::engine::EngineError> {
            unreachable!()
        }
        async fn ping(&self) -> Result<(), crate::engine::EngineError> {
            Ok(())
        }
        async fn execute(
            &self,
            _: &crate::engine::VendorQuery,
        ) -> Result<agentic_core::result::QueryResult, crate::engine::EngineError> {
            Err(crate::engine::EngineError::ApiError {
                status: 400,
                body: "bad request".into(),
            })
        }
    }

    let mut s = AnalyticsSolver::new(
        LlmClient::new("dummy").into(),
        SemanticCatalog::empty(),
        Box::new(StubConnector),
    )
    .with_engine(std::sync::Arc::new(ErrorEngine));

    let vq = crate::engine::VendorQuery {
        payload: serde_json::json!({}),
    };
    let solution = AnalyticsSolution {
        payload: SolutionPayload::Vendor(vq),
        solution_source: SolutionSource::VendorEngine("error_vendor".to_string()),
        connector_name: "default".to_string(),
        semantic_query: None,
    };

    let err = s.execute_solution(solution).await.unwrap_err().0;
    assert!(
        matches!(&err, AnalyticsError::VendorError { vendor_name, .. } if vendor_name == "error_vendor"),
        "expected VendorError, got: {err:?}"
    );
}
