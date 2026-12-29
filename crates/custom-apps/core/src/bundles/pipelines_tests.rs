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

fn replace_manifest() -> Value {
    json!({ "pipelines": { "github": {
        "source": "pull-github",
        "resources": {
            "issues": { "disposition": "merge", "primaryKey": ["id"] },
            "labels": { "disposition": "replace" }
        }
    }}})
}

/// A `replace` resource's table, or a child of it, changes identity on every
/// run, so a table watch on it is refused; another resource's table is fine.
#[test]
fn a_watch_on_a_replace_table_is_refused() {
    let watcher = |table: &str| {
        (
            "on-labels".to_string(),
            json!({ "on": { "table": format!("airhouse:app_acme.{table}") } }),
        )
    };
    for table in ["labels", "LABELS", "labels__colors"] {
        assert_eq!(
            refused(&replace_manifest(), &[source(), watcher(table)]),
            "pipeline_replace_table_watched",
            "{table}"
        );
    }
    for table in ["issues", "labelsx", "issues__labels"] {
        check(Some(&replace_manifest()), &[source(), watcher(table)])
            .unwrap_or_else(|e| panic!("{table}: {e:?}"));
    }
}

fn migration(sql: &str) -> DeclaredMigration {
    DeclaredMigration {
        filename: "0001_init.sql".into(),
        checksum: String::new(),
        sql: sql.into(),
    }
}

/// A migration may not create, alter or drop a table a resource owns, by any
/// case or as a child; a view over one, and other tables, pass.
#[test]
fn a_migration_over_a_pipeline_table_is_refused() {
    let m = replace_manifest();
    for sql in [
        "CREATE TABLE app_acme.issues (id INTEGER);",
        "CREATE TABLE IF NOT EXISTS app_acme.\"Issues\" (id INTEGER);",
        "CREATE TABLE app_acme.issues__assignees (id INTEGER);",
        "ALTER TABLE app_acme.labels ADD COLUMN color VARCHAR;",
        "DROP TABLE IF EXISTS app_acme.labels;",
        "DROP TABLE app_acme.notes, app_acme.issues;",
        "ALTER TABLE app_acme.notes RENAME TO issues;",
        "CREATE VIEW app_acme.issues AS SELECT 1 AS id;",
    ] {
        let e = check_migration_overlap(Some(&m), &[migration(sql)], "acme").expect_err(sql);
        assert_eq!(e.check, "pipeline_table_in_migration", "{sql}");
    }
    for sql in [
        "CREATE VIEW app_acme.open_issues AS SELECT * FROM app_acme.issues;",
        "CREATE TABLE app_acme.notes (id INTEGER);",
        "CREATE TABLE app_acme.issuesx (id INTEGER);",
    ] {
        check_migration_overlap(Some(&m), &[migration(sql)], "acme")
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
    }
    // No pipelines, no check.
    check_migration_overlap(
        Some(&json!({})),
        &[migration("CREATE TABLE app_acme.issues (id INTEGER);")],
        "acme",
    )
    .unwrap();
}
