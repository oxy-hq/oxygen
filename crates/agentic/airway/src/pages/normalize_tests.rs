use agentic_core::pipeline_manifest::{ColumnSpec, Disposition, ResourceSpec};
use airway::types::{DataType, Record, WriteDisposition};
use serde_json::json;

use super::*;

fn spec(disposition: Disposition, key: &[&str]) -> ResourceSpec {
    ResourceSpec {
        disposition,
        primary_key: (!key.is_empty()).then(|| key.iter().map(|k| k.to_string()).collect()),
        merge_key: None,
        version_column: None,
        business_column: None,
        columns: Default::default(),
    }
}

fn records(v: serde_json::Value) -> Vec<Record> {
    serde_json::from_value(v).unwrap()
}

fn issues() -> Vec<Record> {
    records(json!([
        { "issueId": 1, "title": "a", "labels": [{ "name": "bug" }, { "name": "p1" }] },
        { "issueId": 2, "title": "b", "labels": [] }
    ]))
}

#[test]
fn a_merge_root_replaces_its_children_by_its_propagated_key() {
    let n = normalize(
        "issues",
        &spec(Disposition::Merge, &["issue_id"]),
        issues(),
        "L1",
        None,
    )
    .unwrap();
    let root = &n.schema.tables["issues"];
    assert_eq!(root.write_disposition, WriteDisposition::Merge);
    let child = &n.schema.tables["issues__labels"];
    assert_eq!(child.write_disposition, WriteDisposition::ReplaceByParent);
    assert_eq!(child.root_table.as_deref(), Some("issues"));
    assert_eq!(child.merge_keys(), vec!["_aw_root_key_issue_id"]);
    let rows = &n.tables.tables["issues__labels"];
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r["_aw_root_key_issue_id"] == json!(1)));
    assert!(
        n.tables.tables["issues"]
            .iter()
            .all(|r| r["_aw_load_id"] == json!("L1"))
    );
}

#[test]
fn a_replace_roots_children_are_replaced_with_it_and_append_stays_append() {
    let n = normalize(
        "issues",
        &spec(Disposition::Replace, &[]),
        issues(),
        "L",
        None,
    )
    .unwrap();
    assert_eq!(
        n.schema.tables["issues__labels"].write_disposition,
        WriteDisposition::Replace
    );
    let n = normalize(
        "issues",
        &spec(Disposition::Append, &[]),
        issues(),
        "L",
        None,
    )
    .unwrap();
    assert_eq!(
        n.schema.tables["issues__labels"].write_disposition,
        WriteDisposition::Append
    );
    assert!(
        n.tables.tables["issues__labels"][0]
            .get("_aw_root_key_issue_id")
            .is_none()
    );
}

#[test]
fn a_column_hint_types_the_column_and_an_unknown_type_refuses() {
    let mut s = spec(Disposition::Append, &[]);
    s.columns.insert(
        "title".into(),
        ColumnSpec {
            data_type: Some("json".into()),
        },
    );
    let n = normalize("issues", &s, issues(), "L", None).unwrap();
    assert_eq!(
        n.schema.tables["issues"].columns["title"].data_type,
        DataType::Json
    );
    s.columns.insert(
        "title".into(),
        ColumnSpec {
            data_type: Some("varchar".into()),
        },
    );
    let err = normalize("issues", &s, issues(), "L", None).err().unwrap();
    assert_eq!(err.code, "column_type_unknown");
}

#[test]
fn the_schema_grows_from_what_the_resource_had() {
    let first = normalize(
        "issues",
        &spec(Disposition::Append, &[]),
        issues(),
        "L1",
        None,
    )
    .unwrap();
    let more = records(json!([{ "issueId": 3, "state": "open" }]));
    let next = normalize(
        "issues",
        &spec(Disposition::Append, &[]),
        more,
        "L2",
        Some(first.schema),
    )
    .unwrap();
    let cols = &next.schema.tables["issues"].columns;
    assert!(cols.contains_key("title") && cols.contains_key("state"));
    assert!(next.schema.tables.contains_key("issues__labels"));
}
