//! `query`'s metric usage records, against a recording sink and the fake
//! connector: the FSM's rule (`solver/executing`), one record per successful
//! semantic query, and none for raw `sql` or a failed query. The rollup tier's
//! cases are in `rollup_tests`.

use std::sync::{Arc, Mutex};

use serde_json::json;

use super::query_tests::{Fake, account_catalog, run, tool};
use super::tools::{QueryTool, UsageRecorder};
use crate::metric_sink::AnalyticsMetricSink;

/// One `record_analytics_query` call, as the sink received it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Record {
    pub agent_id: String,
    pub question: String,
    pub measures: Vec<String>,
    pub dimensions: Vec<String>,
    pub sql: String,
}

/// Keeps every record it is given.
#[derive(Debug, Default)]
pub(super) struct Recording(Mutex<Vec<Record>>);

impl Recording {
    pub(super) fn records(&self) -> Vec<Record> {
        self.0.lock().unwrap().clone()
    }
}

impl AnalyticsMetricSink for Recording {
    fn record_analytics_query(
        &self,
        agent_id: &str,
        question: &str,
        measures: &[String],
        dimensions: &[String],
        sql: &str,
    ) {
        self.0.lock().unwrap().push(Record {
            agent_id: agent_id.into(),
            question: question.into(),
            measures: measures.to_vec(),
            dimensions: dimensions.to_vec(),
            sql: sql.into(),
        });
    }
}

pub(super) const AGENT: &str = "agents/sales.agentic.yml";
pub(super) const QUESTION: &str = "total amount by district?";

/// `t` reporting to a fresh recording sink, attributed to [`AGENT`] and
/// [`QUESTION`], as a served host attaches it.
pub(super) fn recorded(t: QueryTool) -> (QueryTool, Arc<Recording>) {
    let sink = Arc::new(Recording::default());
    let usage = Arc::new(UsageRecorder::default());
    usage.attach(sink.clone(), AGENT, QUESTION);
    (t.with_usage(usage), sink)
}

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

/// The agent id, the question, the measures and dimensions as named (not the
/// time dimensions, which the FSM leaves out too), and the SQL that ran.
#[tokio::test]
async fn a_semantic_query_records_its_members_and_sql() {
    let db = Fake::new(3);
    let (t, sink) = recorded(tool(&[("warehouse", db.clone())], Some(account_catalog())));
    let args = json!({"semantic": {
        "measures": ["account.total_amount"],
        "dimensions": ["account.district_id"]
    }});
    let reply = run(&t, args).await.unwrap();
    let sql = reply.value["sql"].as_str().unwrap().to_string();
    assert_eq!(db.seen(), vec![sql.clone()]);
    assert_eq!(
        sink.records(),
        vec![Record {
            agent_id: AGENT.into(),
            question: QUESTION.into(),
            measures: strings(&["account.total_amount"]),
            dimensions: strings(&["account.district_id"]),
            sql,
        }]
    );
}

/// The arguments sent without the `semantic` wrapper are the same query, and
/// the same record.
#[tokio::test]
async fn the_flattened_semantic_form_records_the_same() {
    let db = Fake::new(3);
    let (t, sink) = recorded(tool(&[("warehouse", db)], Some(account_catalog())));
    let args = json!({
        "measures": ["account.total_amount"],
        "dimensions": ["account.district_id"],
        "limit": 5
    });
    let reply = run(&t, args).await.unwrap();
    assert_eq!(reply.artifacts[0].payload["source"], "semantic");
    let records = sink.records();
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].measures, strings(&["account.total_amount"]));
    assert_eq!(records[0].dimensions, strings(&["account.district_id"]));
    assert_eq!(records[0].sql, reply.value["sql"].as_str().unwrap());
}

/// The FSM records only a semantic-layer solution: raw SQL names no members.
#[tokio::test]
async fn raw_sql_records_nothing() {
    let db = Fake::new(3);
    let (t, sink) = recorded(tool(&[("warehouse", db.clone())], Some(account_catalog())));
    run(&t, json!({"sql": "select * from account"}))
        .await
        .unwrap();
    assert_eq!(db.seen().len(), 1);
    assert!(sink.records().is_empty(), "{:?}", sink.records());
}

/// The FSM records in its `Ok` arm only.
#[tokio::test]
async fn a_failed_semantic_query_records_nothing() {
    let db = Fake::failing("relation \"account\" does not exist");
    let (t, sink) = recorded(tool(&[("warehouse", db.clone())], Some(account_catalog())));
    let args = json!({"semantic": {"measures": ["account.total_amount"]}});
    let reply = run(&t, args).await.unwrap();
    assert!(reply.text.starts_with("query failed:"), "{}", reply.text);
    assert_eq!(db.seen().len(), 1);
    assert!(sink.records().is_empty(), "{:?}", sink.records());
}

/// A query refused before it runs (an unknown member) records nothing.
#[tokio::test]
async fn a_refused_semantic_query_records_nothing() {
    let db = Fake::new(3);
    let (t, sink) = recorded(tool(&[("warehouse", db.clone())], Some(account_catalog())));
    let args = json!({"semantic": {"measures": ["account.totl_amount"]}});
    run(&t, args).await.unwrap_err();
    assert!(db.seen().is_empty());
    assert!(sink.records().is_empty(), "{:?}", sink.records());
}

/// No sink attached (a headless run): the query runs and nothing is recorded,
/// and a sink attached afterwards sees only later queries.
#[tokio::test]
async fn an_unattached_recorder_records_nothing() {
    let db = Fake::new(3);
    let usage = Arc::new(UsageRecorder::default());
    let t = tool(&[("warehouse", db.clone())], Some(account_catalog())).with_usage(usage.clone());
    let args = json!({"semantic": {"measures": ["account.total_amount"]}});
    run(&t, args.clone()).await.unwrap();
    let sink = Arc::new(Recording::default());
    usage.attach(sink.clone(), AGENT, QUESTION);
    run(&t, args).await.unwrap();
    assert_eq!(db.seen().len(), 2);
    assert_eq!(sink.records().len(), 1, "{:?}", sink.records());
}
