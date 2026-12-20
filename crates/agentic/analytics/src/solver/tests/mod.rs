use super::clarifying::build_triage_user_prompt;
use super::interpreting::build_interpret_user_prompt;
use super::prompts::format_session_turns_section;
use super::*;
use crate::llm::LlmClient;
use crate::{
    AnalyticsError, AnalyticsIntent, AnalyticsResult, AnalyticsSolution, QuerySpec, QuestionType,
    ResultShape, SemanticCatalog, SolutionPayload, SolutionSource,
};
use agentic_core::connector::{ConnectorError, DatabaseConnector, ExecutionResult, SqlDialect};
use agentic_core::state::ProblemState;
use agentic_core::{BackTarget, DomainSolver, QueryResult};
use async_trait::async_trait;

mod automation_path;
mod connector_routing;
mod diagnose_routing;
mod prompt_builders;
mod sql_file;
mod sql_generation_mode;
mod suspension_resume;
mod vendor_engine;

// ── StubConnector — always returns an error ────────────────────────────────

struct StubConnector;

#[async_trait]
impl agentic_core::connector::DatabaseConnector for StubConnector {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::DuckDb
    }

    async fn execute_query(
        &self,
        _sql: &str,
        _limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        Err(ConnectorError::Other("stub".into()))
    }
}

// ── Fixtures ──────────────────────────────────────────────────────────────

fn make_solver() -> AnalyticsSolver {
    AnalyticsSolver::new(
        LlmClient::new("dummy").into(),
        SemanticCatalog::empty(),
        Box::new(StubConnector),
    )
}

/// Build a SemanticCatalog with orders + customers views for tests
/// that need table names in prompts.
#[allow(dead_code)]
fn make_semantic_catalog_with_tables() -> SemanticCatalog {
    use crate::airlayer_compat;
    let orders_yaml = r#"
name: orders
description: Orders
table: orders
dimensions:
  - name: order_id
type: number
expr: order_id
  - name: revenue
type: number
expr: revenue
  - name: date
type: date
expr: date
"#;
    let customers_yaml = r#"
name: customers
description: Customers
table: customers
dimensions:
  - name: customer_id
type: number
expr: customer_id
  - name: region
type: string
expr: region
"#;
    let views = vec![
        airlayer_compat::parse_view_yaml(orders_yaml).unwrap(),
        airlayer_compat::parse_view_yaml(customers_yaml).unwrap(),
    ];
    let layer = oxy_airlayer_compat::SemanticLayer::new(views, None);
    let dialects = oxy_airlayer_compat::DatasourceDialectMap::with_default(
        oxy_airlayer_compat::Dialect::DuckDB,
    );
    let engine = oxy_airlayer_compat::SemanticEngine::from_semantic_layer(layer, dialects).unwrap();
    SemanticCatalog::from_engine(engine)
}

fn make_intent() -> AnalyticsIntent {
    AnalyticsIntent {
        raw_question: "What is total revenue by region?".into(),
        summary: "Total revenue broken down by region".into(),
        question_type: QuestionType::Breakdown,
        metrics: vec!["revenue".into()],
        dimensions: vec!["region".into()],
        filters: vec![],
        history: vec![],
        spec_hint: None,
        selected_automation: None,
        semantic_query: Default::default(),
        semantic_confidence: 0.0,
    }
}

fn make_spec() -> QuerySpec {
    QuerySpec {
        intent: make_intent(),
        resolved_metrics: vec!["orders.revenue".into()],
        resolved_filters: vec![],
        resolved_tables: vec!["orders".into(), "customers".into()],
        join_path: vec![("orders".into(), "customers".into(), "customer_id".into())],
        expected_result_shape: ResultShape::Table {
            columns: vec!["region".into(), "revenue".into()],
        },
        assumptions: vec![],
        solution_source: Default::default(),
        precomputed: None,
        context: None,
        connector_name: "default".to_string(),
        query_request_item: None,
        query_request: None,
        compile_error: None,
    }
}

fn make_solution() -> AnalyticsSolution {
    AnalyticsSolution {
        payload: SolutionPayload::Sql(String::new()),
        solution_source: Default::default(),
        connector_name: "default".to_string(),
        semantic_query: None,
    }
}

fn make_result() -> AnalyticsResult {
    AnalyticsResult::single(
        QueryResult {
            columns: vec![],
            rows: vec![],
            total_row_count: 0,
            truncated: false,
        },
        None,
    )
}

fn make_run_ctx() -> agentic_core::orchestrator::RunContext<AnalyticsDomain> {
    agentic_core::orchestrator::RunContext {
        intent: None,
        spec: None,
        retry_ctx: None,
    }
}

/// RunContext pre-populated with an intent — used by tests that simulate
/// recovery from a `BackTarget::Solve` back-edge, where the intent is no
/// longer embedded in the spec (HasIntent removed) but is available in ctx.
fn make_run_ctx_with_intent() -> agentic_core::orchestrator::RunContext<AnalyticsDomain> {
    agentic_core::orchestrator::RunContext {
        intent: Some(make_intent()),
        spec: None,
        retry_ctx: None,
    }
}

// ── SQL file (verified-query) path through the Specifying handler ─────────

/// Write `content` to a fresh `.sql` file under a unique sub-directory of the
/// system temp dir, returning its absolute path. The test owns cleanup.
fn write_temp_sql(name: &str, content: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "oxy_sql_test_{}_{}",
        std::process::id(),
        // Cheap per-call uniqueness so concurrent tests don't collide.
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path
}

/// Build a multi-connector solver with a named connector in addition to the
/// default. Used to verify the SQL file `database:` annotation routes to a
/// specific connector.
fn make_solver_with_named_connector(name: &str) -> AnalyticsSolver {
    use std::collections::HashMap;
    use std::sync::Arc;
    let mut connectors: HashMap<String, Arc<dyn DatabaseConnector>> = HashMap::new();
    connectors.insert("default".to_string(), Arc::new(StubConnector));
    connectors.insert(name.to_string(), Arc::new(StubConnector));
    AnalyticsSolver::new_multi(
        LlmClient::new("dummy").into(),
        SemanticCatalog::empty(),
        connectors,
        "default".to_string(),
    )
}

// ── Prompt builder: session turns injection ───────────────────────────────

fn make_completed_turn(
    question: &str,
    answer: &str,
) -> agentic_core::CompletedTurn<AnalyticsDomain> {
    agentic_core::CompletedTurn {
        intent: AnalyticsIntent {
            raw_question: question.into(),
            summary: String::new(),
            question_type: QuestionType::Breakdown,
            metrics: vec![],
            dimensions: vec![],
            filters: vec![],
            history: vec![],
            spec_hint: None,
            selected_automation: None,
            semantic_query: Default::default(),
            semantic_confidence: 0.0,
        },
        spec: None,
        answer: crate::AnalyticsAnswer {
            text: answer.into(),
            display_blocks: vec![],
            spec_hint: None,
        },
        trace_id: "t-test".into(),
    }
}

#[allow(dead_code)]
fn make_hypothesis() -> crate::types::DomainHypothesis {
    crate::types::DomainHypothesis {
        summary: "The user wants revenue broken down by region.".into(),
        question_type: QuestionType::Breakdown,
        time_scope: None,
        confidence: 0.9,
        ambiguities: vec![],
        ambiguity_questions: vec![],
        selected_automation_path: None,
        semantic_query: None,
        semantic_confidence: 0.0,
        missing_members: vec![],
    }
}

// ── Budget-exhaustion suspension / resume tests ───────────────────────────

/// Minimal Anthropic-style mock provider used in budget-exhaustion tests.
///
/// Returns one pre-scripted `Vec<Chunk>` per `stream()` call and records
/// the `messages` array sent on each call so tests can assert the resume
/// conversation structure.
struct ScriptedProvider {
    rounds: std::sync::Mutex<std::collections::VecDeque<Vec<crate::llm::Chunk>>>,
    captured: std::sync::Arc<std::sync::Mutex<Vec<Vec<serde_json::Value>>>>,
}

impl ScriptedProvider {
    fn new(
        rounds: Vec<Vec<crate::llm::Chunk>>,
        captured: std::sync::Arc<std::sync::Mutex<Vec<Vec<serde_json::Value>>>>,
    ) -> Self {
        Self {
            rounds: std::sync::Mutex::new(rounds.into()),
            captured,
        }
    }
}

#[async_trait]
impl crate::llm::LlmProvider for ScriptedProvider {
    async fn stream(
        &self,
        _system: &str,
        _system_date_suffix: &str,
        messages: &[serde_json::Value],
        _tools: &[agentic_core::tools::ToolDef],
        _thinking: &crate::llm::ThinkingConfig,
        _response_schema: Option<&crate::llm::ResponseSchema>,
        _max_tokens_override: Option<u32>,
    ) -> Result<
        std::pin::Pin<
            Box<
                dyn futures_core::Stream<Item = Result<crate::llm::Chunk, crate::llm::LlmError>>
                    + Send,
            >,
        >,
        crate::llm::LlmError,
    > {
        self.captured.lock().unwrap().push(messages.to_vec());
        let chunks = self.rounds.lock().unwrap().pop_front().unwrap_or_default();
        Ok(Box::pin(tokio_stream::iter(
            chunks.into_iter().map(Ok::<_, crate::llm::LlmError>),
        )))
    }

    fn assistant_message(&self, blocks: &[crate::llm::ContentBlock]) -> serde_json::Value {
        let content: Vec<serde_json::Value> = blocks
            .iter()
            .map(|b| match b {
                crate::llm::ContentBlock::Text { text } => {
                    serde_json::json!({"type": "text", "text": text})
                }
                crate::llm::ContentBlock::ToolUse {
                    id, name, input, ..
                } => {
                    serde_json::json!({"type":"tool_use","id":id,"name":name,"input":input})
                }
                other => serde_json::to_value(format!("{other:?}")).unwrap(),
            })
            .collect();
        serde_json::json!({"role": "assistant", "content": content})
    }

    fn tool_result_messages(&self, results: &[(String, String, bool)]) -> Vec<serde_json::Value> {
        let blocks: Vec<serde_json::Value> = results
            .iter()
            .map(|(id, content, is_error)| {
                serde_json::json!({
                    "type": "tool_result",
                    "tool_use_id": id,
                    "content": content,
                    "is_error": is_error
                })
            })
            .collect();
        vec![serde_json::json!({"role": "user", "content": blocks})]
    }

    fn model_name(&self) -> &str {
        "scripted"
    }
}

fn make_solver_with_provider(provider: impl crate::llm::LlmProvider + 'static) -> AnalyticsSolver {
    AnalyticsSolver::new(
        LlmClient::with_provider(provider).into(),
        SemanticCatalog::empty(),
        Box::new(StubConnector),
    )
}

/// Helper: a `Chunk` sequence that emits some text then hits MaxTokens.
fn chunks_text_then_max_tokens(text: &str) -> Vec<crate::llm::Chunk> {
    vec![
        crate::llm::Chunk::Text(text.to_string()),
        crate::llm::Chunk::Done(crate::llm::Usage {
            input_tokens: 10,
            output_tokens: 4096,
            stop_reason: crate::llm::StopReason::MaxTokens,
            ..Default::default()
        }),
    ]
}

/// Helper: a `Chunk` sequence that emits a single tool call (triggers rounds).
fn chunks_tool_call(id: &str, name: &str) -> Vec<crate::llm::Chunk> {
    vec![
        crate::llm::Chunk::ToolCall(crate::llm::ToolCallChunk {
            id: id.to_string(),
            name: name.to_string(),
            input: serde_json::json!({}),
            provider_data: None,
        }),
        crate::llm::Chunk::Done(crate::llm::Usage {
            ..Default::default()
        }),
    ]
}

// ── DuckDB binder-error back-edge regression ──────────────────────────────

#[cfg(feature = "duckdb-test")]
mod duckdb_integration;

// ── VendorEngine routing tests ────────────────────────────────────────────

/// Minimal mock engine: `translate()` always succeeds; `execute()` returns
/// a single row with column `"n"` = 42.
struct OkEngine;

#[async_trait]
impl crate::engine::SemanticEngine for OkEngine {
    fn vendor_name(&self) -> &str {
        "test_vendor"
    }

    fn translate(
        &self,
        _ctx: &crate::engine::TranslationContext,
        _intent: &AnalyticsIntent,
    ) -> Result<crate::engine::VendorQuery, crate::engine::EngineError> {
        Ok(crate::engine::VendorQuery {
            payload: serde_json::json!({ "measures": ["orders.revenue"] }),
        })
    }

    async fn ping(&self) -> Result<(), crate::engine::EngineError> {
        Ok(())
    }

    async fn execute(
        &self,
        _query: &crate::engine::VendorQuery,
    ) -> Result<agentic_core::result::QueryResult, crate::engine::EngineError> {
        use agentic_core::result::{CellValue, QueryRow};
        Ok(QueryResult {
            columns: vec!["n".to_string()],
            rows: vec![QueryRow(vec![CellValue::Number(42.0)])],
            total_row_count: 1,
            truncated: false,
        })
    }
}

/// Engine whose `translate()` always returns `TranslationFailed`.
#[allow(dead_code)]
struct FailEngine;

#[async_trait]
impl crate::engine::SemanticEngine for FailEngine {
    fn vendor_name(&self) -> &str {
        "fail_vendor"
    }

    fn translate(
        &self,
        _ctx: &crate::engine::TranslationContext,
        _intent: &AnalyticsIntent,
    ) -> Result<crate::engine::VendorQuery, crate::engine::EngineError> {
        Err(crate::engine::EngineError::TranslationFailed(
            "unsupported query".into(),
        ))
    }

    async fn ping(&self) -> Result<(), crate::engine::EngineError> {
        Ok(())
    }

    async fn execute(
        &self,
        _query: &crate::engine::VendorQuery,
    ) -> Result<agentic_core::result::QueryResult, crate::engine::EngineError> {
        unreachable!("FailEngine::execute should never be called")
    }
}

// ── SQL-generation mode (output: mode: sql) ──────────────────────────────────

/// Stub connector that succeeds on `execute_query` — used to confirm
/// the LIMIT-0 smoke check passes for syntactically valid SQL.
struct OkConnector;

#[async_trait]
impl agentic_core::connector::DatabaseConnector for OkConnector {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::DuckDb
    }

    async fn execute_query(
        &self,
        _sql: &str,
        _limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        Ok(ExecutionResult {
            result: agentic_core::QueryResult {
                columns: vec![],
                rows: vec![],
                total_row_count: 0,
                truncated: false,
            },
            summary: agentic_core::connector::ResultSummary {
                row_count: 0,
                columns: vec![],
            },
        })
    }
}

fn sql_mode_solver_with_ok_connector() -> AnalyticsSolver {
    AnalyticsSolver::new(
        LlmClient::new("dummy").into(),
        SemanticCatalog::empty(),
        Box::new(OkConnector),
    )
    .with_sql_generation_mode(true)
}

fn make_sql_solution(source: SolutionSource, sql: &str) -> AnalyticsSolution {
    AnalyticsSolution {
        payload: SolutionPayload::Sql(sql.to_string()),
        solution_source: source,
        connector_name: "default".to_string(),
        semantic_query: None,
    }
}

// ── Connector routing policy ─────────────────────────────────────────────────
//
// `resolve_solution_connector` decides whether a query runs where its view says
// it should. Getting it wrong does not fail loudly — it answers from a different
// warehouse, in a different SQL dialect, and reports the number as fact. These
// pin the three branches and the invariant the dialect fix rests on.

fn routing_connectors(
    names: &[&str],
) -> std::collections::HashMap<String, std::sync::Arc<dyn DatabaseConnector>> {
    names
        .iter()
        .map(|n| {
            (
                n.to_string(),
                std::sync::Arc::new(StubConnector) as std::sync::Arc<dyn DatabaseConnector>,
            )
        })
        .collect()
}
