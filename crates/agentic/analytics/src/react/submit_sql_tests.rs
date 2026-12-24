//! `submit_sql`, and the run that ends only through it.

use std::collections::HashMap;
use std::sync::Arc;

use agentic_core::connector::DatabaseConnector;
use agentic_core::react::{Effect, Tool, ToolFailure, ToolReply};
use serde_json::{Value, json};

use super::files::{FileEntry, FileKind, WorkspaceFiles};
use super::query_tests::{Fake, account_catalog, cx};
use super::run::{ReactAnalytics, ReactInputs, SqlOnly};
use super::tools::{QueryDeps, SubmitSqlTool, Unverified};
use crate::SemanticCatalog;

const WHY: &str = "sales can't be opened read-only";

/// `submit_sql` over `open`, which can be opened read-only, and `closed`,
/// which cannot.
fn submit(
    open: &[(&str, &Arc<Fake>)],
    closed: &[(&str, &Arc<Fake>)],
    catalog: Option<SemanticCatalog>,
) -> SubmitSqlTool {
    let deps = QueryDeps {
        connectors: connectors(open),
        catalog: catalog.map(Arc::new),
        default_connector: None,
        semantic_only: false,
        verified: Default::default(),
        rollups: None,
    };
    SubmitSqlTool::new(deps, unverified(closed))
}

fn connectors(dbs: &[(&str, &Arc<Fake>)]) -> HashMap<String, Arc<dyn DatabaseConnector>> {
    dbs.iter()
        .map(|(n, c)| (n.to_string(), Arc::clone(c) as Arc<dyn DatabaseConnector>))
        .collect()
}

fn unverified(dbs: &[(&str, &Arc<Fake>)]) -> HashMap<String, Unverified> {
    let one = |(name, connector)| {
        let why = WHY.to_string();
        (name, Unverified { connector, why })
    };
    connectors(dbs).into_iter().map(one).collect()
}

async fn call(t: &SubmitSqlTool, args: Value) -> Result<ToolReply, ToolFailure> {
    t.call(args, &cx()).await
}

fn by_district() -> Value {
    json!({"semantic": {
        "measures": ["account.total_amount"],
        "dimensions": ["account.district_id"]
    }})
}

/// The reply is the SQL and nothing else: a citation-like string, a trailing
/// semicolon and a trailing comment all survive. The warehouse only planned it.
#[tokio::test]
async fn submitted_sql_is_returned_verbatim() {
    let db = Fake::new(3);
    let t = submit(&[("wh", &db)], &[], None);
    assert_eq!(t.effect(), Effect::Finish);
    for sql in [
        "select '{{result:r1}}' as marker from t",
        "select id from t;",
        "select id from t -- every one",
    ] {
        let reply = call(&t, json!({ "sql": sql })).await.unwrap();
        assert_eq!(reply.text, sql);
        let ran = db.seen().pop().unwrap();
        assert!(ran.ends_with("\n) AS __oxy_smoke LIMIT 0"), "{ran}");
    }
}

#[tokio::test]
async fn a_write_is_refused_before_it_reaches_the_database() {
    let db = Fake::new(3);
    let t = submit(&[("wh", &db)], &[], None);
    assert!(call(&t, json!({"sql": "delete from t"})).await.is_err());
    assert!(db.seen().is_empty(), "{:?}", db.seen());
}

/// The database's error is the tool's, so the loop does not take the call for
/// a finish and the model can fix the SQL.
#[tokio::test]
async fn sql_the_warehouse_rejects_goes_back_to_the_model() {
    let db = Fake::failing("column nme does not exist");
    let t = submit(&[("wh", &db)], &[], None);
    let e = call(&t, json!({"sql": "select nme from t"})).await;
    let e = e.expect_err("the database rejected it");
    assert!(e.error.contains("column nme does not exist"), "{}", e.error);
}

/// A database that cannot be opened read-only takes a compiled query and no
/// raw SQL, and gets no statement either way.
#[tokio::test]
async fn an_unsupported_database_takes_semantic_and_never_gets_a_statement() {
    let db = Fake::new(3);
    let t = submit(&[], &[("sales", &db)], Some(account_catalog()));
    let compiled = call(&t, by_district()).await.unwrap().text;
    assert!(compiled.to_lowercase().contains("sum"), "{compiled}");
    let e = call(&t, json!({"sql": "select 1"})).await.expect_err("raw");
    assert_eq!(e.error, WHY);
    assert!(db.seen().is_empty(), "{:?}", db.seen());
}

fn analytics(open: &[(&str, &Arc<Fake>)], closed: &[(&str, &Arc<Fake>)]) -> ReactAnalytics {
    let entry = FileEntry {
        path: "account.view.yml".into(),
        kind: FileKind::View,
        content: String::new(),
    };
    ReactAnalytics::new(ReactInputs {
        instructions: String::new(),
        databases: connectors(open),
        catalog: Some(Arc::new(account_catalog())),
        default_connector: None,
        files: Arc::new(WorkspaceFiles::from_entries(vec![entry])),
        semantic_only: false,
        advisor: false,
        preagg: None,
        can_ask: true,
        sql_only: Some(SqlOnly {
            unverified: unverified(closed),
        }),
    })
}

fn names(a: &ReactAnalytics) -> Vec<&'static str> {
    a.toolset.tools.iter().map(|t| t.def().name).collect()
}

fn find(a: &ReactAnalytics, name: &str) -> Arc<dyn Tool> {
    let mut tools = a.toolset.tools.iter();
    tools.find(|t| t.def().name == name).unwrap().clone()
}

/// `query` reaches only the database that opens read-only; the prompt lists
/// the other apart, and `submit_sql` still takes a query for it.
#[tokio::test]
async fn query_sees_only_supported_databases() {
    let (open, closed) = (Fake::new(1), Fake::new(1));
    let a = analytics(&[("wh", &open)], &[("sales", &closed)]);
    assert_eq!(names(&a), ["search", "read", "query", "submit_sql"]);

    let query = find(&a, "query");
    let args = json!({"sql": "select 1", "database": "sales"});
    let e = query.call(args, &cx()).await.expect_err("not offered");
    assert_eq!(e.error, "no database sales");
    let args = json!({"sql": "select 1"});
    assert!(query.call(args, &cx()).await.is_ok(), "wh is the only one");
    assert!(closed.seen().is_empty());

    let prompt = &a.toolset.system_prompt;
    let (can, cannot) = prompt
        .split_once("Databases you cannot query")
        .expect("two lists");
    assert!(can.contains("- wh (") && !can.contains("- sales ("));
    assert!(cannot.contains("- sales ("), "{prompt}");
}

/// With no database it can open, the run has no `query`; its rules never name
/// a tool it lacks or ask for citations; and it must finish by submitting.
#[test]
fn a_run_that_cannot_query_is_not_told_to() {
    let a = analytics(&[], &[("sales", &Fake::new(1))]);
    assert_eq!(names(&a), ["search", "read", "submit_sql"]);
    let prompt = &a.toolset.system_prompt;
    for absent in ["`query`", "ask_user", "`chart`", "{{result", "(read-only)"] {
        assert!(!prompt.contains(absent), "{absent}: {prompt}");
    }
    let must = a.must_finish.as_ref().expect("a finish is due");
    assert_eq!(must.failure, "the agent finished without returning SQL");
    let takes = &find(&a, "submit_sql").def().parameters["properties"];
    assert!(takes.get("semantic").is_some() && takes.get("sql").is_none());
}
