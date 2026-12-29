use airway::schema::Table;
use serde_json::json;

use super::*;

fn schema_of(tables: &[(&str, Option<&str>)]) -> Schema {
    let mut s = Schema::new("p");
    for (name, root) in tables {
        let mut t = Table::new(*name);
        t.root_table = root.map(str::to_string);
        s.tables.insert(name.to_string(), t);
    }
    s
}

#[test]
fn a_resource_with_no_row_reads_as_zeros_and_no_cursor() {
    let row = ResourceRow::default();
    assert_eq!((row.version, row.epoch, row.cursor_version), (0, 0, 0));
    assert!(row.schema.is_none());
    assert_eq!(row.cursor("issues"), None);
}

#[test]
fn the_cursor_lives_where_airway_connectors_keep_theirs() {
    let state = with_cursor(&PipelineState::default(), "issues", json!({"since": "a"}));
    let row = ResourceRow {
        state,
        ..ResourceRow::default()
    };
    assert_eq!(row.cursor("issues"), Some(json!({"since": "a"})));
    assert_eq!(
        row.state.resource_states["issues"].custom[CONNECTOR_STATE_KEY],
        json!({"since": "a"})
    );
    assert_eq!(row.cursor("comments"), None);
}

#[test]
fn a_null_cursor_is_no_cursor() {
    let state = with_cursor(&PipelineState::default(), "issues", serde_json::Value::Null);
    let row = ResourceRow {
        state,
        ..ResourceRow::default()
    };
    assert_eq!(row.cursor("issues"), None);
}

#[test]
fn with_cursor_keeps_the_resource_alone_and_its_other_custom_keys() {
    let mut state = with_cursor(&PipelineState::default(), "issues", json!(1));
    state
        .resource_states
        .get_mut("issues")
        .unwrap()
        .custom
        .insert("other".into(), json!("kept"));
    state
        .resource_states
        .insert("comments".into(), ResourceState::default());
    let next = with_cursor(&state, "issues", json!(2));
    assert_eq!(
        next.resource_states.len(),
        1,
        "another resource's state leaked in"
    );
    let issues = &next.resource_states["issues"];
    assert_eq!(issues.custom[CONNECTOR_STATE_KEY], json!(2));
    assert_eq!(issues.custom["other"], json!("kept"));
}

#[test]
fn a_slice_holds_the_root_and_its_children_only() {
    let schema = schema_of(&[
        ("issues", None),
        ("issues__labels", Some("issues")),
        ("issues__legacy", None),
        ("comments", None),
        ("comments__reactions", Some("comments")),
    ]);
    let slice = slice_schema(&schema, "issues");
    let mut names: Vec<&String> = slice.tables.keys().collect();
    names.sort();
    assert_eq!(names, ["issues", "issues__labels", "issues__legacy"]);
    assert_eq!(slice_schema(&schema, "comments").tables.len(), 2);
    assert!(slice_schema(&schema, "users").tables.is_empty());
}
