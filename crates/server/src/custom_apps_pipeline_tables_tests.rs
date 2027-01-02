//! The pipeline tables read without Airhouse: which tables and keys, the
//! statements and their check, the caps, and what a failure says.

use std::sync::Mutex;

use agentic_airway::schema_compat::DataType;
use agentic_core::pipeline_manifest::PipelineSpec;
use serde_json::json;

use super::*;

const SCHEMA: &str = "app_acme__dev_pilot";

fn ask(keys: bool, limit: u32) -> TablesAsk {
    TablesAsk {
        resources: Vec::new(),
        keys,
        offset: 0,
        limit,
    }
}

fn spec(resources: serde_json::Value) -> PipelineSpec {
    serde_json::from_value(json!({ "source": "pull-acme", "resources": resources })).unwrap()
}

/// One landed table: its name, parent, disposition and key columns.
type Landing = (
    &'static str,
    Option<&'static str>,
    WriteDisposition,
    Vec<&'static str>,
);

/// A landed schema of `tables`.
fn landed_schema(tables: Vec<Landing>) -> Schema {
    let mut schema = Schema::new("acme");
    for (name, parent, disposition, keys) in tables {
        let t = schema.ensure_table(name);
        t.parent = parent.map(str::to_string);
        t.write_disposition = disposition;
        t.ensure_column("body", DataType::Text);
        for k in keys {
            t.ensure_column(k, DataType::Text).primary_key = true;
        }
    }
    schema
}

/// A reader that answers by the statement's shape and keeps every statement.
struct Fake {
    seen: Mutex<Vec<String>>,
    answer: Box<dyn Fn(&str) -> Result<Rows, ReadFailure> + Send + Sync>,
}

impl Fake {
    fn new(answer: impl Fn(&str) -> Result<Rows, ReadFailure> + Send + Sync + 'static) -> Self {
        Self {
            seen: Mutex::default(),
            answer: Box::new(answer),
        }
    }
}

#[async_trait]
impl TableReader for Fake {
    async fn query(&self, _workspace_id: Uuid, sql: &str) -> Result<Rows, ReadFailure> {
        self.seen.lock().unwrap().push(sql.to_string());
        (self.answer)(sql)
    }
}

fn cells<const N: usize>(rows: &[[&str; N]]) -> Rows {
    rows.iter()
        .map(|r| r.iter().map(|c| Some((*c).to_string())).collect())
        .collect()
}

fn is_keys(sql: &str) -> bool {
    sql.contains(" OFFSET ")
}
fn is_duplicates(sql: &str) -> bool {
    sql.contains("HAVING count(*) > 1 ORDER BY")
}

#[test]
fn the_environment_schema_of_a_sandbox_is_its_sibling() {
    let env = AppEnvironment::parse("dev-pilot").unwrap();
    assert_eq!(
        crate::drivers::pipeline_page::dataset_for("acme", &env).unwrap(),
        SCHEMA
    );
}

#[test]
fn a_root_keeps_the_manifest_key_order_and_a_replacing_table_adds_its_buffer() {
    let spec = spec(json!({
        "messages": { "disposition": "replacing", "primaryKey": ["ts", "channel"] },
    }));
    let schema = landed_schema(vec![
        (
            "messages",
            None,
            WriteDisposition::Replacing,
            vec!["channel", "ts"],
        ),
        (
            "messages__files",
            Some("messages"),
            WriteDisposition::Append,
            vec![],
        ),
    ]);
    let landed = Landed {
        name: "messages".into(),
        spec: &spec.resources["messages"],
        schema: Some(schema),
    };
    let a = ask(false, 10);
    let plan = Plan {
        schema: SCHEMA,
        ask: &a,
    };
    let got = targets(&plan, &landed);
    let shape: Vec<(&str, &str, TableKind, Vec<&str>)> = got
        .iter()
        .map(|t| {
            (
                t.schema.as_str(),
                t.table.as_str(),
                t.kind,
                t.key.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        vec![
            (SCHEMA, "messages", TableKind::Root, vec!["ts", "channel"]),
            (
                "app_acme__dev_pilot_raw",
                "messages",
                TableKind::RawBuffer,
                vec![]
            ),
            (SCHEMA, "messages__files", TableKind::Child, vec![]),
        ]
    );
}

/// A `replace_by_parent` table's merge key names the parent, which many rows
/// share: it is never the duplicate check's key.
#[test]
fn a_replace_by_parent_table_is_checked_by_its_row_key_never_its_parent_scope() {
    let by_parent = WriteDisposition::ReplaceByParent;
    // A separate merge key: the primary key names a row.
    assert_eq!(row_identity(&by_parent, vec!["id"], true), vec!["id"]);
    // No merge key: the primary key is the parent scope, so only counted.
    assert!(row_identity(&by_parent, vec!["issue_id"], false).is_empty());
    // Every other disposition: the primary key.
    assert_eq!(
        row_identity(&WriteDisposition::Merge, vec!["id"], false),
        vec!["id"]
    );
    assert!(row_identity(&WriteDisposition::Append, vec![], false).is_empty());
}

#[test]
fn nothing_landed_reads_nothing() {
    let spec = spec(json!({ "issues": { "disposition": "merge", "primaryKey": ["id"] } }));
    let landed = Landed {
        name: "issues".into(),
        spec: &spec.resources["issues"],
        schema: None,
    };
    let a = ask(true, 10);
    let plan = Plan {
        schema: SCHEMA,
        ask: &a,
    };
    assert!(targets(&plan, &landed).is_empty());
}

/// Every statement the read builds passes its own check, odd names included.
#[test]
fn every_built_statement_is_one_read_of_the_environment_schemas() {
    let a = ask(true, 10_000);
    let plan = Plan {
        schema: SCHEMA,
        ask: &a,
    };
    for (table, key) in [
        ("issues", vec!["id".to_string()]),
        (
            "we\"ird; DROP TABLE x",
            vec!["a\"b".to_string(), "ts".to_string()],
        ),
        ("events", vec![]),
    ] {
        let target = Target {
            schema: SCHEMA.into(),
            table: table.into(),
            kind: TableKind::Root,
            key,
        };
        let s = statements(&plan, &target);
        for sql in [Some(s.counts), s.duplicates, s.keys].into_iter().flatten() {
            assert!(sql.starts_with("SELECT "), "{sql}");
            admit_statement(&sql, &plan.allowed()).unwrap_or_else(|e| panic!("{sql}: {e}"));
        }
    }
}

#[test]
fn the_check_refuses_anything_but_one_select() {
    let allowed = [SCHEMA.to_string(), format!("{SCHEMA}_raw")];
    for sql in [
        "INSERT INTO \"app_acme__dev_pilot\".\"issues\" VALUES (1)",
        "DELETE FROM \"app_acme__dev_pilot\".\"issues\"",
        "DROP TABLE \"app_acme__dev_pilot\".\"issues\"",
        "CREATE TABLE \"app_acme__dev_pilot\".\"x\" AS SELECT 1",
        "SELECT count(*) FROM \"app_acme__dev_pilot\".\"issues\"; DROP TABLE \"app_acme__dev_pilot\".\"issues\"",
        "SET threads = 1",
        "",
    ] {
        assert!(admit_statement(sql, &allowed).is_err(), "{sql}");
    }
}

#[test]
fn the_check_refuses_other_schemas() {
    let allowed = [SCHEMA.to_string(), format!("{SCHEMA}_raw")];
    for sql in [
        // Production's schema, another environment's, another app's.
        "SELECT count(*) FROM \"app_acme\".\"issues\"",
        "SELECT count(*) FROM \"app_acme__staging\".\"issues\"",
        "SELECT count(*) FROM \"app_other__dev_pilot\".\"issues\"",
        // A join that reaches outside.
        "SELECT count(*) FROM \"app_acme__dev_pilot\".\"issues\" i JOIN \"app_acme\".\"issues\" p ON i.id = p.id",
        // A subquery that reaches outside.
        "SELECT (SELECT count(*) FROM \"app_acme__dev_pilot\".\"issues\"), (SELECT count(*) FROM main.secrets)",
        // No schema: whatever the search path says.
        "SELECT count(*) FROM issues",
        // A catalog-qualified name, and a table function.
        "SELECT count(*) FROM lake.\"app_acme__dev_pilot\".\"issues\"",
        "SELECT * FROM read_parquet('s3://bucket/x.parquet')",
        // No table at all.
        "SELECT 1",
    ] {
        assert!(admit_statement(sql, &allowed).is_err(), "{sql}");
    }
}

fn one_resource(spec: &PipelineSpec, schema: Schema) -> Vec<Landed<'_>> {
    vec![Landed {
        name: "issues".into(),
        spec: &spec.resources["issues"],
        schema: Some(schema),
    }]
}

#[tokio::test]
async fn counts_duplicates_and_a_capped_key_page() {
    let spec = spec(json!({ "issues": { "disposition": "merge", "primaryKey": ["id"] } }));
    let landed = one_resource(
        &spec,
        landed_schema(vec![("issues", None, WriteDisposition::Merge, vec!["id"])]),
    );
    let reader = Fake::new(|sql| {
        Ok(if is_keys(sql) {
            // The page asks for one more than the limit.
            cells(&[["1"], ["2"], ["3"], ["4"]])
        } else if is_duplicates(sql) {
            cells(&[["2", "3"]])
        } else {
            cells(&[["6", "4", "1"]])
        })
    });
    let a = ask(true, 3);
    let plan = Plan {
        schema: SCHEMA,
        ask: &a,
    };
    let got = read_all(&reader, Uuid::nil(), &plan, &landed)
        .await
        .unwrap();
    let t = &got[0].tables[0];
    assert_eq!(got[0].disposition, "merge");
    assert_eq!(
        (t.rows, t.distinct_keys, t.duplicate_keys),
        (Some(6), Some(4), Some(1))
    );
    assert_eq!(
        t.duplicates,
        vec![DuplicateKey {
            key: vec![Some("2".into())],
            rows: 3
        }]
    );
    let page = t.keys.as_ref().expect("keys asked");
    assert_eq!(page.values.len(), 3, "capped at the limit");
    assert!(page.truncated, "and says more follow");
    let seen = reader.seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert!(
        seen.iter().any(|s| s.contains("LIMIT 4 OFFSET 0")),
        "{seen:?}"
    );
}

#[tokio::test]
async fn no_duplicates_sends_no_sample_and_keys_are_only_read_when_asked() {
    let spec = spec(json!({ "issues": { "disposition": "merge", "primaryKey": ["id"] } }));
    let landed = one_resource(
        &spec,
        landed_schema(vec![("issues", None, WriteDisposition::Merge, vec!["id"])]),
    );
    let reader = Fake::new(|_| Ok(cells(&[["2", "2", "0"]])));
    let a = ask(false, 10);
    let plan = Plan {
        schema: SCHEMA,
        ask: &a,
    };
    let got = read_all(&reader, Uuid::nil(), &plan, &landed)
        .await
        .unwrap();
    let t = &got[0].tables[0];
    assert_eq!(t.duplicate_keys, Some(0));
    assert!(t.duplicates.is_empty() && t.keys.is_none());
    assert_eq!(reader.seen.lock().unwrap().len(), 1, "the counts alone");
}

#[tokio::test]
async fn a_table_airhouse_does_not_have_is_missing() {
    let spec = spec(json!({ "issues": { "disposition": "merge", "primaryKey": ["id"] } }));
    let landed = one_resource(
        &spec,
        landed_schema(vec![("issues", None, WriteDisposition::Merge, vec!["id"])]),
    );
    let reader = Fake::new(|_| Err(ReadFailure::Missing));
    let a = ask(true, 10);
    let plan = Plan {
        schema: SCHEMA,
        ask: &a,
    };
    let got = read_all(&reader, Uuid::nil(), &plan, &landed)
        .await
        .unwrap();
    let t = &got[0].tables[0];
    assert!(t.missing);
    assert_eq!(t.rows, None);
}

#[tokio::test]
async fn a_failed_read_is_503_and_names_the_table_only() {
    let spec = spec(json!({ "issues": { "disposition": "merge", "primaryKey": ["id"] } }));
    let landed = one_resource(
        &spec,
        landed_schema(vec![("issues", None, WriteDisposition::Merge, vec!["id"])]),
    );
    let reader = Fake::new(|_| Err(ReadFailure::Failed("the statement timed out")));
    let a = ask(false, 10);
    let plan = Plan {
        schema: SCHEMA,
        ask: &a,
    };
    let err = read_all(&reader, Uuid::nil(), &plan, &landed)
        .await
        .expect_err("failed");
    assert_eq!(
        (err.status, err.code),
        (StatusCode::SERVICE_UNAVAILABLE, "airhouse_read_failed")
    );
    assert!(
        err.message.contains("app_acme__dev_pilot.issues"),
        "{}",
        err.message
    );
}

/// A statement that fails the check is never sent.
#[tokio::test]
async fn a_statement_that_fails_the_check_is_not_sent() {
    let reader = Fake::new(|_| Ok(Vec::new()));
    let a = ask(false, 10);
    // A plan whose schema is not the target's: the check refuses the target.
    let plan = Plan {
        schema: SCHEMA,
        ask: &a,
    };
    let target = Target {
        schema: "app_acme".into(),
        table: "issues".into(),
        kind: TableKind::Root,
        key: vec!["id".into()],
    };
    let err = read_table(&reader, Uuid::nil(), &plan, target)
        .await
        .expect_err("refused");
    assert_eq!(err.code, "statement_refused");
    assert!(reader.seen.lock().unwrap().is_empty());
}
