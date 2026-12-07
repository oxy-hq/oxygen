//! One definition of an automation task.
//!
//! The typed definition (`oxy_config::model::Task`) is what validation and the
//! generated schemas read; the runner decodes the same type. These tests pin
//! the three things that move with that:
//!
//! - every automation YAML in the repository that the typed `Automation`
//!   accepts also loads in the runner, with the same tasks;
//! - rows that earlier code stored (the compiled body, the run's state, a
//!   queued step's config) still deserialize;
//! - inputs the runner has always accepted still load.

use std::path::{Path, PathBuf};

use oxy_config::model::{
    Automation, ExecuteSQLTask, HttpRequestTask, LoopValues, SQL, SemanticFilterType, Task,
    TaskType,
};
use serde_json::{Value, json};

use crate::config::AutomationConfig;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn automation_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "node_modules" && name != "target" {
                automation_files(&path, out);
            }
        } else if name.ends_with(".automation.yml") || name.ends_with(".procedure.yml") {
            out.push(path);
        }
    }
}

fn tasks_json(tasks: &[Task]) -> Value {
    serde_json::to_value(tasks).expect("tasks serialize")
}

fn runner_load(yaml: &str) -> Result<AutomationConfig, String> {
    // The compile boundary stores the YAML as JSON; the runner reads it back.
    let raw: Value = serde_yaml::from_str(yaml).map_err(|e| e.to_string())?;
    serde_json::from_value(raw).map_err(|e| e.to_string())
}

/// What validates also loads in the runner, with the same meaning: the tasks
/// the typed definition reads and the tasks the runner reads are equal, and no
/// task of either fell through to `Unknown`.
#[test]
fn every_automation_yaml_the_schema_accepts_loads_in_the_runner() {
    let root = workspace_root();
    let mut files = Vec::new();
    for dir in [
        "examples",
        "example_new",
        "demo_project",
        "tests",
        "sdk/cli/fixtures",
    ] {
        automation_files(&root.join(dir), &mut files);
    }
    assert!(files.len() >= 25, "found only {} automations", files.len());

    let mut agreed = 0;
    for file in &files {
        let yaml = std::fs::read_to_string(file).expect("readable");
        let Ok(typed) = serde_yaml::from_str::<Automation>(&yaml) else {
            continue; // rejected by the schema: not a case of "validates"
        };
        let runner = runner_load(&yaml)
            .unwrap_or_else(|e| panic!("{} validates but does not load: {e}", file.display()));
        assert_eq!(
            tasks_json(&typed.tasks),
            tasks_json(&runner.tasks),
            "{}",
            file.display()
        );
        assert_eq!(typed.description, runner.description, "{}", file.display());
        assert_eq!(typed.consistency_prompt, runner.consistency_prompt);
        // A task of a kind neither side knows (a case that exists to be rejected) is
        // `Unknown` on both; it is not a file that validates.
        if typed
            .tasks
            .iter()
            .all(|t| !matches!(t.task_type, TaskType::Unknown))
        {
            assert!(
                runner.tasks.iter().all(|t| t.invalid.is_none()),
                "{}",
                file.display()
            );
            agreed += 1;
        }
    }
    assert!(agreed >= 20, "only {agreed} of {} agreed", files.len());
}

/// A compiled body, a run's state and a queued step config written before the
/// two definitions were one: raw I/O bodies, a partial body, the retired
/// `export` / `cache` keys, a loop with raw values, a pre-resolved child.
#[test]
fn rows_written_by_earlier_code_still_deserialize() {
    let stored = json!({
        "name": "weekly",
        "description": "",
        "variables": { "region": "emea" },
        "consistency_prompt": null,
        "consistency_model": null,
        "tasks": [
            { "name": "load", "type": "execute_sql", "database": "wh",
              "sql_query": "select 1", "variables": { "n": 3, "s": "{{ region }}" } },
            { "name": "partial", "type": "execute_sql", "name_only": true },
            { "name": "sem", "type": "semantic_query", "topic": "sales",
              "dimensions": ["sales.region"], "measures": ["sales.total"],
              "filters": [{ "field": "sales.region", "op": "contains", "value": "e" }],
              "orders": [{ "field": "sales.total" }] },
            { "name": "kept", "type": "execute_sql", "database": "wh", "sql_file": "a.sql",
              "export": { "format": "csv", "path": 3 }, "cache": "nonsense" },
            { "name": "each", "type": "loop_sequential", "values": ["a", "b"],
              "tasks": [{ "name": "fmt", "type": "formatter", "template": "{{ value }}" }] },
            { "name": "each_tpl", "type": "loop_sequential", "values": "{{ rows }}",
              "tasks": [] },
            { "name": "branch", "type": "conditional",
              "conditions": [{ "if": "x", "tasks": [] }], "else": [] },
            { "name": "child", "type": "workflow", "src": "child.automation.yml",
              "resolved_tasks": [{ "name": "c", "type": "formatter", "template": "t" }] },
            { "name": "ask", "type": "agent", "agent_ref": "a.agentic.yml", "prompt": "p",
              "output": { "mode": "sql" } },
            { "name": "old", "type": "visualize", "anything": 1 },
            { "name": "ping", "type": "http_request", "url": "https://x.test",
              "headers": { "a": 1, "b": "{{ s }}" }, "timeout_secs": 500 }
        ]
    });
    let config: AutomationConfig = serde_json::from_value(stored).expect("a stored body loads");
    assert_eq!(config.tasks.len(), 11);

    // The raw body that never carried a real shape does not stop the load; the
    // step reports it when the runner reaches it.
    let partial = &config.tasks[1];
    assert!(matches!(partial.task_type, TaskType::Unknown));
    assert!(
        partial
            .invalid
            .as_deref()
            .is_some_and(|m| m.starts_with("execute_sql"))
    );
    // ...and the reason survives the run's state being stored and read back.
    let again: Task = serde_json::from_value(serde_json::to_value(partial).unwrap()).unwrap();
    assert_eq!(again.invalid, partial.invalid);

    let TaskType::SemanticQuery(sem) = &config.tasks[2].task_type else {
        panic!("a semantic_query");
    };
    assert!(matches!(
        sem.query.filters.first().map(|f| &f.filter_type),
        Some(SemanticFilterType::Contains(_))
    ));
    assert_eq!(sem.query.orders[0].direction, "asc");

    // Retired keys never stop a load.
    assert!(matches!(config.tasks[3].task_type, TaskType::ExecuteSQL(_)));
    assert!(config.tasks[3].cache.is_none());

    let TaskType::LoopSequential(each) = &config.tasks[4].task_type else {
        panic!("a loop");
    };
    assert!(matches!(&each.values, LoopValues::Array(v) if v.len() == 2));
    let TaskType::LoopSequential(tpl) = &config.tasks[5].task_type else {
        panic!("a loop");
    };
    assert!(matches!(&tpl.values, LoopValues::Template(_)));

    let TaskType::SubAutomation(child) = &config.tasks[7].task_type else {
        panic!("a sub-automation");
    };
    assert_eq!(child.resolved_tasks.len(), 1);

    assert!(matches!(config.tasks[9].task_type, TaskType::Unknown));

    let TaskType::HttpRequest(HttpRequestTask {
        headers,
        timeout_secs,
        ..
    }) = &config.tasks[10].task_type
    else {
        panic!("an http_request");
    };
    assert_eq!(
        headers["a"],
        json!(1),
        "a non-string header value is kept, then skipped"
    );
    assert_eq!(
        *timeout_secs, 500,
        "the runner clamps at run time, as it always did"
    );

    // What the run's state stores now reads back as the same tasks.
    let again: AutomationConfig =
        serde_json::from_value(serde_json::to_value(&config).unwrap()).expect("round trip");
    assert_eq!(tasks_json(&config.tasks), tasks_json(&again.tasks));
}

/// A queued step's config is one task, serialized by the decider and read back
/// by the executor.
#[test]
fn a_queued_step_config_still_deserializes() {
    for step in [
        json!({ "name": "s", "type": "execute_sql", "database": "wh", "sql_query": "select 1" }),
        json!({ "name": "s", "type": "formatter", "template": "t" }),
        json!({ "name": "s", "type": "http_request", "url": "https://x.test" }),
    ] {
        let task: Task = serde_json::from_value(step).expect("a step loads");
        assert!(task.invalid.is_none());
    }
}

/// `sql_query` wins over `sql_file` when a body names both, as it always did.
#[test]
fn sql_query_wins_over_sql_file() {
    let task: ExecuteSQLTask = serde_json::from_value(
        json!({ "database": "wh", "sql_query": "select 1", "sql_file": "a.sql" }),
    )
    .expect("loads");
    assert!(matches!(task.sql, SQL::Query { .. }));
}
