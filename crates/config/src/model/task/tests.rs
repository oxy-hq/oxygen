//! The one task definition: the keys it has always read, the wire tags, and what it
//! refuses or lets through.

use super::*;
use crate::validate::ValidationContext;
use serde_json::json;

fn empty_context() -> ValidationContext {
    ValidationContext {
        config: Config {
            defaults: None,
            models: vec![],
            databases: vec![],
            builder_agent: None,
            timezone: None,
            workspace_path: std::path::PathBuf::new(),
            repositories: vec![],
            integrations: vec![],
            slack_legacy: None,
            mcp: None,
            protected_branches: None,
            base_branch: None,
            admins: vec![],
            health_check: None,
            pre_aggregations: None,
        },
    }
}

fn task(v: Value) -> Task {
    serde_json::from_value(v).expect("a task loads")
}

#[test]
fn the_wire_tags_are_unchanged() {
    for (ty, body) in [
        ("workflow", json!({ "src": "child.automation.yml" })),
        ("loop_sequential", json!({ "values": ["a"], "tasks": [] })),
        ("formatter", json!({ "template": "t" })),
        ("airway", json!({ "pipeline": "p.airway.yml" })),
    ] {
        let mut v = json!({ "name": "s", "type": ty });
        v.as_object_mut()
            .unwrap()
            .extend(body.as_object().unwrap().clone());
        let t = task(v);
        assert_eq!(t.task_type.tag(), ty);
        assert_eq!(serde_json::to_value(&t).unwrap()["type"], ty);
    }
}

#[test]
fn a_body_that_does_not_decode_is_an_unknown_step_with_the_reason() {
    let t = task(json!({ "name": "s", "type": "execute_sql", "database": "wh" }));
    assert!(matches!(t.task_type, TaskType::Unknown));
    let why = t.invalid.as_deref().expect("the reason");
    assert!(why.starts_with("execute_sql: "), "{why}");
    // The validator refuses it, naming the reason.
    let err = t.validate_with(&empty_context()).expect_err("refused");
    assert!(err.to_string().contains("execute_sql"), "{err}");
}

#[test]
fn only_the_five_io_kinds_load_leniently() {
    let err = serde_json::from_value::<Task>(json!({ "name": "s", "type": "formatter" }))
        .expect_err("a formatter without a template is refused");
    assert!(err.to_string().contains("template"), "{err}");
}

#[test]
fn retired_export_and_cache_keys_never_stop_a_load() {
    for bad in [json!(3), json!("x"), json!({ "format": 1 })] {
        let t = task(json!({
            "name": "s", "type": "formatter", "template": "t", "export": bad, "cache": bad,
        }));
        assert!(t.cache.is_none() && t.invalid.is_none());
    }
}

#[test]
fn semantic_inputs_the_runner_accepted_still_load() {
    let t = task(json!({
        "name": "s", "type": "semantic_query", "topic": "t",
        "filters": [{ "field": "a.b", "op": "contains", "value": "x" }],
        "order": [{ "field": "a.b" }],
    }));
    let TaskType::SemanticQuery(body) = &t.task_type else {
        panic!("loaded as {}", t.task_type.tag());
    };
    assert!(matches!(
        body.query.filters[0].filter_type,
        SemanticFilterType::Contains(_)
    ));
    assert_eq!(body.query.orders[0].direction, "asc");
}

#[test]
fn a_sql_variable_that_is_not_a_string_loads() {
    let t = task(json!({
        "name": "s", "type": "execute_sql", "database": "wh", "sql_query": "select 1",
        "variables": { "n": 3, "b": true },
    }));
    assert!(matches!(t.task_type, TaskType::ExecuteSQL(_)));
}

#[test]
fn http_headers_and_form_that_are_not_strings_load() {
    let t = task(json!({
        "name": "s", "type": "http_request", "url": "https://x.test",
        "headers": { "a": 1 }, "form": { "b": null },
    }));
    assert!(matches!(t.task_type, TaskType::HttpRequest(_)));
}

#[test]
fn an_undecoded_step_in_an_else_branch_is_refused() {
    let t = task(json!({
        "name": "c", "type": "conditional",
        "conditions": [{ "if": "x", "tasks": [] }],
        "else": [{ "name": "s", "type": "execute_sql", "database": "wh" }],
    }));
    let err = t.validate_with(&empty_context()).expect_err("refused");
    assert!(err.to_string().contains("execute_sql"), "{err}");
}

#[test]
fn loop_values_that_are_not_a_list_or_template_are_refused_but_load() {
    let t = task(json!({ "name": "l", "type": "loop_sequential", "values": 5, "tasks": [] }));
    let err = t.validate_with(&empty_context()).expect_err("refused");
    assert!(err.to_string().contains("loop values"), "{err}");
}

/// A typed document refuses a file with an undecodable step, at any depth, naming the reason.
#[test]
fn a_typed_document_refuses_an_undecodable_step() {
    let bad = "{ name: s, type: execute_sql, database: wh }";
    for yaml in [
        format!("tasks:\n  - {bad}\n"),
        format!(
            "tasks:\n  - name: c\n    type: conditional\n    conditions:\n      - if: x\n        tasks: []\n    else:\n      - {bad}\n"
        ),
        format!(
            "tasks:\n  - name: l\n    type: loop_sequential\n    values: [a]\n    tasks:\n      - {bad}\n"
        ),
    ] {
        let err = serde_yaml::from_str::<Automation>(&yaml).expect_err("refused");
        assert!(err.to_string().contains("execute_sql"), "{err}");
        let err = serde_yaml::from_str::<AutomationWithRawVariables>(&yaml).expect_err("refused");
        assert!(err.to_string().contains("execute_sql"), "{err}");
    }
}
