//! Tests for the shared anomaly tools (`crate::exec::anomalies`): their
//! definitions and the executor. Moved from `tools/tests.rs` with the code.

use agentic_llm::validate_openai_strict_schema;

#[test]
fn anomaly_tools_are_openai_strict_compatible() {
    use crate::exec::anomaly_tools;
    let tools = anomaly_tools();
    for tool in &tools {
        let violations = validate_openai_strict_schema(&tool.parameters, tool.name);
        assert!(
            violations.is_empty(),
            "tool '{}' violates OpenAI strict mode:\n  {}",
            tool.name,
            violations.join("\n  ")
        );
    }
}

#[test]
fn anomaly_tools_returns_three_tools() {
    use crate::exec::anomaly_tools;
    assert_eq!(anomaly_tools().len(), 3);
    let names: Vec<&str> = anomaly_tools().iter().map(|t| t.name).collect();
    assert!(names.contains(&"list_anomalies"));
    assert!(names.contains(&"detect_anomalies"));
    assert!(names.contains(&"explain_anomaly"));
}

#[tokio::test]
async fn list_anomalies_returns_empty_for_null_store() {
    use crate::anomaly_store::{
        AnomalyFilter, AnomalyRecord, AnomalyStoreError, DetectAndUpsertResult, DetectRequest,
    };
    use crate::exec::{AnomalyToolContext, execute_anomaly_tool};
    use crate::metric_tree_runner::MetricTreeRunnerError;
    use oxy_airlayer_compat::DatabaseConfig;
    use oxy_airlayer_compat::SemanticLayer;
    use oxy_airlayer_compat::engine::metric_tree_ops::{
        ExplainConfig, ExplainResult, OpportunityResult,
    };

    struct NullStore;
    #[async_trait::async_trait]
    impl crate::anomaly_store::AnomalyStore for NullStore {
        async fn list(
            &self,
            _: uuid::Uuid,
            _: AnomalyFilter,
        ) -> Result<Vec<AnomalyRecord>, AnomalyStoreError> {
            Ok(vec![])
        }
        async fn get(
            &self,
            _: uuid::Uuid,
            _: uuid::Uuid,
        ) -> Result<Option<AnomalyRecord>, AnomalyStoreError> {
            Ok(None)
        }
        async fn detect_and_upsert(
            &self,
            _: uuid::Uuid,
            _: DetectRequest,
        ) -> Result<DetectAndUpsertResult, AnomalyStoreError> {
            Ok(DetectAndUpsertResult {
                anomalies: vec![],
                total_observations: 0,
                message: None,
                missing_periods: vec![],
            })
        }
        async fn get_explain_cache(
            &self,
            _: uuid::Uuid,
            _: uuid::Uuid,
        ) -> Result<Option<serde_json::Value>, AnomalyStoreError> {
            Ok(None)
        }
        async fn set_explain_cache(
            &self,
            _: uuid::Uuid,
            _: uuid::Uuid,
            _: serde_json::Value,
        ) -> Result<(), AnomalyStoreError> {
            Ok(())
        }
    }

    struct NullRunner;
    #[async_trait::async_trait]
    impl crate::metric_tree_runner::MetricTreeRunner for NullRunner {
        async fn load_layer(&self) -> Result<SemanticLayer, MetricTreeRunnerError> {
            Err(MetricTreeRunnerError::LayerLoad("test stub".into()))
        }
        async fn list_databases(&self) -> Vec<DatabaseConfig> {
            vec![]
        }
        async fn run_explain(
            &self,
            _: String,
            _: String,
            _: (String, String),
            _: (String, String),
            _: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
            _: ExplainConfig,
        ) -> Result<ExplainResult, MetricTreeRunnerError> {
            Err(MetricTreeRunnerError::Op("test stub".into()))
        }
        async fn run_opportunity(
            &self,
            _: String,
            _: String,
            _: (String, String),
            _statistic: oxy_airlayer_compat::engine::metric_tree_ops::BenchmarkStatistic,
        ) -> Result<OpportunityResult, MetricTreeRunnerError> {
            Err(MetricTreeRunnerError::Op("test stub".into()))
        }
        async fn get_dimension_values(
            &self,
            _: String,
            _: String,
            _: u32,
        ) -> Result<Vec<String>, MetricTreeRunnerError> {
            Ok(vec![])
        }
        async fn run_time_series(
            &self,
            _: String,
            _: String,
            _: String,
            _: (String, String),
            _: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
            _: Option<String>,
        ) -> Result<Vec<(String, f64)>, MetricTreeRunnerError> {
            Ok(vec![])
        }
    }

    let ctx = AnomalyToolContext {
        workspace_id: uuid::Uuid::nil(),
        store: &NullStore,
        runner: &NullRunner,
    };

    let result = execute_anomaly_tool(
        "list_anomalies",
        serde_json::json!({
            "measure": "revenue",
            "time_dimension": "created_at",
            "granularity": "day",
            "period_start": "2024-01-01T00:00:00Z",
            "period_end": "2024-01-31T00:00:00Z"
        }),
        &ctx,
    )
    .await
    .unwrap();

    assert_eq!(result["count"], 0);
    assert!(result["anomalies"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn detect_anomalies_returns_message_when_insufficient_data() {
    use crate::anomaly_store::{
        AnomalyFilter, AnomalyRecord, AnomalyStoreError, DetectAndUpsertResult, DetectRequest,
    };
    use crate::exec::{AnomalyToolContext, execute_anomaly_tool};
    use crate::metric_tree_runner::MetricTreeRunnerError;
    use oxy_airlayer_compat::DatabaseConfig;
    use oxy_airlayer_compat::SemanticLayer;
    use oxy_airlayer_compat::engine::metric_tree_ops::{
        ExplainConfig, ExplainResult, OpportunityResult,
    };

    struct ThinStore;
    #[async_trait::async_trait]
    impl crate::anomaly_store::AnomalyStore for ThinStore {
        async fn list(
            &self,
            _: uuid::Uuid,
            _: AnomalyFilter,
        ) -> Result<Vec<AnomalyRecord>, AnomalyStoreError> {
            Ok(vec![])
        }
        async fn get(
            &self,
            _: uuid::Uuid,
            _: uuid::Uuid,
        ) -> Result<Option<AnomalyRecord>, AnomalyStoreError> {
            Ok(None)
        }
        async fn detect_and_upsert(
            &self,
            _: uuid::Uuid,
            _: DetectRequest,
        ) -> Result<DetectAndUpsertResult, AnomalyStoreError> {
            // Simulate "not enough data" — return empty with a message.
            Ok(DetectAndUpsertResult {
                anomalies: vec![],
                total_observations: 3,
                message: Some("Not enough data: 3 observations, need at least 8".into()),
                missing_periods: vec![],
            })
        }
        async fn get_explain_cache(
            &self,
            _: uuid::Uuid,
            _: uuid::Uuid,
        ) -> Result<Option<serde_json::Value>, AnomalyStoreError> {
            Ok(None)
        }
        async fn set_explain_cache(
            &self,
            _: uuid::Uuid,
            _: uuid::Uuid,
            _: serde_json::Value,
        ) -> Result<(), AnomalyStoreError> {
            Ok(())
        }
    }

    struct ThinRunner;
    #[async_trait::async_trait]
    impl crate::metric_tree_runner::MetricTreeRunner for ThinRunner {
        async fn load_layer(&self) -> Result<SemanticLayer, MetricTreeRunnerError> {
            Err(MetricTreeRunnerError::LayerLoad("stub".into()))
        }
        async fn list_databases(&self) -> Vec<DatabaseConfig> {
            vec![]
        }
        async fn run_explain(
            &self,
            _: String,
            _: String,
            _: (String, String),
            _: (String, String),
            _: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
            _: ExplainConfig,
        ) -> Result<ExplainResult, MetricTreeRunnerError> {
            Err(MetricTreeRunnerError::Op("stub".into()))
        }
        async fn run_opportunity(
            &self,
            _: String,
            _: String,
            _: (String, String),
            _statistic: oxy_airlayer_compat::engine::metric_tree_ops::BenchmarkStatistic,
        ) -> Result<OpportunityResult, MetricTreeRunnerError> {
            Err(MetricTreeRunnerError::Op("stub".into()))
        }
        async fn get_dimension_values(
            &self,
            _: String,
            _: String,
            _: u32,
        ) -> Result<Vec<String>, MetricTreeRunnerError> {
            Ok(vec![])
        }
        async fn run_time_series(
            &self,
            _: String,
            _: String,
            _: String,
            _: (String, String),
            _: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
            _: Option<String>,
        ) -> Result<Vec<(String, f64)>, MetricTreeRunnerError> {
            // Only 3 data points — not enough for weekly seasonality (needs ≥ 8).
            Ok(vec![
                ("2024-01-01T00:00:00Z".into(), 100.0),
                ("2024-01-02T00:00:00Z".into(), 110.0),
                ("2024-01-03T00:00:00Z".into(), 90.0),
            ])
        }
    }

    let ctx = AnomalyToolContext {
        workspace_id: uuid::Uuid::nil(),
        store: &ThinStore,
        runner: &ThinRunner,
    };

    let result = execute_anomaly_tool(
        "detect_anomalies",
        serde_json::json!({
            "measure": "revenue",
            "time_dimension": "created_at",
            "granularity": "day",
            "period_start": "2024-01-01",
            "period_end": "2024-01-31"
        }),
        &ctx,
    )
    .await
    .unwrap();

    assert_eq!(result["count"], 0);
    assert!(
        result["message"]
            .as_str()
            .unwrap()
            .contains("Not enough data")
    );
}
