use serde_json::json;

use super::*;

fn manifest(source: &str) -> Value {
    json!({ "pipelines": { "github": {
        "source": source,
        "resources": { "issues": { "disposition": "merge", "primaryKey": ["id"] } }
    }}})
}

fn source() -> (String, Value) {
    (
        "pull-github".to_string(),
        json!({ "pipelineSource": true, "timeoutSeconds": 120 }),
    )
}

fn refused(manifest: &Value, specs: &[(String, Value)]) -> String {
    check(Some(manifest), specs).expect_err("refused").check
}

#[test]
fn a_marked_source_passes() {
    check(Some(&manifest("pull-github")), &[source()]).unwrap();
}

#[test]
fn no_block_passes() {
    check(Some(&json!({})), &[]).unwrap();
    check(None, &[]).unwrap();
}

#[test]
fn the_block_checks_run_first() {
    let mut m = manifest("pull-github");
    m["pipelines"]["github"]["limits"] = json!({ "recordsPerPage": 1_000_000 });
    assert_eq!(refused(&m, &[source()]), "pipeline_limit_out_of_range");
}

#[test]
fn the_source_must_be_declared_and_marked() {
    assert_eq!(
        refused(&manifest("pull-slack"), &[source()]),
        "pipeline_source_missing"
    );
    let unmarked = ("pull-github".to_string(), json!({ "timeoutSeconds": 120 }));
    assert_eq!(
        refused(&manifest("pull-github"), &[unmarked]),
        "pipeline_source_not_marked"
    );
    let marked_false = (
        "pull-github".to_string(),
        json!({ "pipelineSource": false }),
    );
    assert_eq!(
        refused(&manifest("pull-github"), &[marked_false]),
        "pipeline_source_not_marked"
    );
}

#[test]
fn a_source_declares_no_other_door() {
    for (key, value) in [
        ("schedule", json!("*/5 * * * *")),
        ("webhook", json!({ "provider": "github" })),
        ("on", json!("app/thing")),
        ("mail", json!({})),
        ("task", json!(true)),
        ("callable", json!(true)),
        ("check", json!(true)),
        ("route", json!(true)),
    ] {
        let (name, mut spec) = source();
        spec[key] = value;
        assert_eq!(
            refused(&manifest("pull-github"), &[(name, spec)]),
            "pipeline_source_other_trigger",
            "{key}"
        );
    }
    let (name, mut spec) = source();
    spec["route"] = json!(false);
    spec["task"] = json!(false);
    check(Some(&manifest("pull-github")), &[(name, spec)]).unwrap();
}

#[test]
fn an_unused_source_function_is_still_held_to_its_rules() {
    let (name, mut spec) = source();
    spec["schedule"] = json!("* * * * *");
    assert_eq!(
        refused(&json!({}), &[(name, spec)]),
        "pipeline_source_other_trigger"
    );
}

#[test]
fn no_function_watches_an_aw_table() {
    for on in [
        json!({ "table": "airhouse:app_x._aw_fence__github" }),
        json!([{ "table": "airhouse:app_x._aw_pipeline_pages" }]),
    ] {
        let f = ("react".to_string(), json!({ "on": on }));
        assert_eq!(refused(&json!({}), &[f]), "pipeline_internal_table_watched");
    }
    let f = (
        "react".to_string(),
        json!({ "on": { "table": "airhouse:app_x.issues" } }),
    );
    check(Some(&json!({})), &[f]).unwrap();
}
