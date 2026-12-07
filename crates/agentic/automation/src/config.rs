//! The automation document the runner loads and persists.
//!
//! The tasks in it are [`oxy_config::model::Task`]: one definition of an automation
//! task, the one the schema generator reads too (it was two, and a task could validate
//! under one and be read differently by the other). Only the document around them is
//! this crate's, because the runner reads it more leniently than `Automation` does:
//! unknown top-level keys are ignored, and `variables` stays the raw map
//! `effective_variables` merges.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use oxy_config::model::Task;

/// Top-level automation configuration parsed from `.automation.yml` / `.procedure.yml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationConfig {
    #[serde(default)]
    pub name: String,
    pub tasks: Vec<Task>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub variables: Option<HashMap<String, Value>>,
    pub consistency_prompt: Option<String>,
    /// Model reference for the consistency evaluator (e.g. `"claude-haiku-4-5"`).
    /// Resolved via project `config.yml` model definitions.
    pub consistency_model: Option<String>,
}

/// The runner reads an automation LENIENTLY, and these are the only two ways it does:
/// a step of one of the five I/O kinds whose body does not decode loads as an `Unknown`
/// step carrying the reason, and the run fails when it reaches that step. The typed
/// `oxy_config::model::Automation` is the strict reader (it refuses such a file); never
/// use it for a run, and never read this one to decide a file is valid.
impl AutomationConfig {
    /// A definition from its YAML text, as the run reads it.
    pub fn from_yaml_lenient(yaml: &str) -> Result<Self, serde_yaml::Error> {
        serde_yaml::from_str(yaml)
    }

    /// A definition from the JSON the compile or an earlier run stored, which must keep
    /// reading whatever earlier code wrote.
    pub fn from_stored(stored: Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(stored)
    }
}

// ── Semantic query config (re-exported from agentic-semantic) ──────────────
//
// These types now live in `oxy_airlayer_compat::query::config` so the analytics
// domain can construct them without taking a dep on `agentic-automation`.
// Re-exported here to keep existing call sites working.

pub use oxy_airlayer_compat::query::config::{
    ArrayFilter, DateRangeFilter, ScalarFilter, SemanticFilter, SemanticFilterType, SemanticOrder,
    SemanticQueryConfig, TimeDimensionConfig, TimeGranularity,
};

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_config::model::{AgentOutputMode, LoopValues, TaskType};

    #[test]
    fn airway_step_parses_and_keeps_its_wire_tag() {
        // The wire tag is `TaskType`'s `#[serde(rename = "airway")]`; a mismatch
        // would only surface at run time as an `Unknown` step.
        let yaml = r#"
name: ingest_then_rollup
tasks:
  - name: ingest
    type: airway
    pipeline: pipelines/restaurant_analytics.airway.yml
  - name: sales_rollup
    type: execute_sql
    database: pokehouse
    sql_file: rollups/sales_daily_metrics.sql
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(config.tasks.len(), 2);

        match &config.tasks[0].task_type {
            TaskType::Airway(cfg) => {
                assert_eq!(cfg.pipeline, "pipelines/restaurant_analytics.airway.yml");
                assert!(cfg.resources.is_none(), "omitted `resources` runs all");
            }
            other => panic!("expected an Airway step, got {}", other.tag()),
        }
        assert_eq!(config.tasks[0].task_type.tag(), "airway");
    }

    #[test]
    fn airway_step_accepts_an_explicit_resource_subset() {
        let yaml = r#"
name: partial
tasks:
  - name: ingest
    type: airway
    pipeline: p.airway.yml
    resources: [orders, order_checks]
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        match &config.tasks[0].task_type {
            TaskType::Airway(cfg) => {
                assert_eq!(
                    cfg.resources.as_deref(),
                    Some(&["orders".to_string(), "order_checks".to_string()][..])
                );
            }
            other => panic!("expected an Airway step, got {}", other.tag()),
        }
    }

    #[test]
    fn retired_visualize_step_falls_through_to_unknown() {
        // `type: visualize` was retired as a task (the chat agent's
        // `visualize` *tool* replaced it). It must keep parsing — no
        // `deny_unknown_fields` — and land on `Unknown`, which the executor
        // rejects with a clear message rather than silently no-op'ing.
        let yaml = r#"
name: legacy
tasks:
  - name: chart
    type: visualize
    prompt: "plot it"
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        assert!(matches!(config.tasks[0].task_type, TaskType::Unknown));
        assert_eq!(config.tasks[0].task_type.tag(), "unknown");
    }

    #[test]
    fn test_parse_simple_automation() {
        let yaml = r#"
name: test_automation
tasks:
  - name: query_data
    type: execute_sql
    database: my_db
    sql_query: "SELECT * FROM orders"
  - name: summarize
    type: formatter
    template: "Total: {{ query_data }}"
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(config.name, "test_automation");
        assert_eq!(config.tasks.len(), 2);
        assert_eq!(config.tasks[0].name, "query_data");
        assert!(matches!(config.tasks[0].task_type, TaskType::ExecuteSQL(_)));
        assert_eq!(config.tasks[1].name, "summarize");
        assert!(matches!(config.tasks[1].task_type, TaskType::Formatter(_)));
    }

    #[test]
    fn test_parse_agent_task() {
        let yaml = r#"
name: agent_step
tasks:
  - name: analyze
    type: agent
    agent_ref: agents/default.agentic.yml
    prompt: "Analyze the data"
    consistency_run: 3
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        let TaskType::Agent(agent) = &config.tasks[0].task_type else {
            panic!("expected Agent");
        };
        assert_eq!(agent.agent_ref, "agents/default.agentic.yml");
        assert_eq!(agent.prompt, "Analyze the data");
        assert_eq!(agent.consistency_run, 3);
    }

    #[test]
    fn test_parse_loop_task() {
        let yaml = r#"
name: loop_test
tasks:
  - name: per_item
    type: loop_sequential
    values: [apple, banana, cherry]
    concurrency: 2
    tasks:
      - name: detail
        type: execute_sql
        database: db
        sql_query: "SELECT 1"
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        let TaskType::LoopSequential(loop_cfg) = &config.tasks[0].task_type else {
            panic!("expected LoopSequential");
        };
        assert_eq!(loop_cfg.concurrency, 2);
        assert_eq!(loop_cfg.tasks.len(), 1);
        assert!(matches!(loop_cfg.values, LoopValues::Array(_)));
    }

    #[test]
    fn test_parse_sub_automation() {
        let yaml = r#"
name: parent
tasks:
  - name: child
    type: workflow
    src: procedures/child.procedure.yml
    variables:
      fruit: apple
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        let TaskType::SubAutomation(wf) = &config.tasks[0].task_type else {
            panic!("expected SubAutomation");
        };
        assert_eq!(wf.src.to_str().unwrap(), "procedures/child.procedure.yml");
        assert!(wf.variables.is_some());
    }

    #[test]
    fn test_unknown_task_type() {
        let yaml = r#"
name: test
tasks:
  - name: mystery
    type: future_task_type
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        assert!(matches!(config.tasks[0].task_type, TaskType::Unknown));
    }

    /// `export:` and `cache:` wrote into the workspace directory and are
    /// refused at compile (`oxy-compile`), but compile never typed them: a revision
    /// compiled before that still holds whatever the author wrote. The runner never
    /// read them, so even a malformed one must not stop the run from loading.
    #[test]
    fn test_retired_export_and_cache_keys_never_stop_a_load() {
        let yaml = r#"
name: test
tasks:
  - name: sql
    type: agent
    agent_ref: agents/sql.agentic.yml
    prompt: "generate SQL"
    cache:
      enabled: true
      path: "out/cache/{{ groupings.value }}.sql"
    export:
      path: out/x.csv
      format: csv
  - name: broken
    type: formatter
    template: "x"
    cache: true
    export: [1, 2]
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        assert!(matches!(config.tasks[0].task_type, TaskType::Agent(_)));
        assert!(matches!(config.tasks[1].task_type, TaskType::Formatter(_)));
        assert!(config.tasks[1].cache.is_none());
    }

    /// `output: { mode: sql }` round-trips through the agent task
    /// config so the analytics pipeline can shortcut the FSM after
    /// SQL is produced.
    #[test]
    fn test_parse_agent_output_sql_mode() {
        let yaml = r#"
name: test
tasks:
  - name: gen_sql
    type: agent
    agent_ref: agents/sales.agentic.yml
    prompt: "{{ question }}"
    output:
      mode: sql
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        let TaskType::Agent(agent) = &config.tasks[0].task_type else {
            panic!("expected agent task");
        };
        let output = agent.output.as_ref().expect("output parsed");
        assert_eq!(output.mode, AgentOutputMode::Sql);
    }

    /// Default output mode is `Answer` — existing automations without an
    /// `output:` block keep their natural-language interpretation.
    #[test]
    fn test_agent_output_mode_defaults_to_answer() {
        let yaml = r#"
name: test
tasks:
  - name: ask
    type: agent
    agent_ref: a.yml
    prompt: "x"
"#;
        let config: AutomationConfig = serde_yaml::from_str(yaml).unwrap();
        let TaskType::Agent(agent) = &config.tasks[0].task_type else {
            panic!("expected agent task");
        };
        assert!(agent.output.is_none());
    }
}
