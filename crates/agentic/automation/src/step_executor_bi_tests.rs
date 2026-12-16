//! The `omni_query` and `looker_query` steps over fake ports: what the step
//! asks the port, how it shapes the answer, and that every failure reads as
//! it did when the step called the vendor client itself.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agentic_core::connector::DatabaseConnector;
use async_trait::async_trait;
use serde_json::{Value, json};

use super::run_automation_step;
use crate::ports::{
    LookerConnection, LookerExploreQueries, LookerExploreQuery, LookerQueryError, LookerRows,
    OmniConnection, OmniQueryError, OmniTopicAnswer, OmniTopicQueries, OmniTopicQuery, StepPorts,
};
use crate::workspace::WorkspaceContext;
use agentic_core::workspace_host::IntegrationConfig;

/// A host with one Omni integration (`omni`) and one Looker one (`looker`).
struct Host;

/// `Host`'s egress tenant.
const WORKSPACE: uuid::Uuid = uuid::Uuid::from_u128(7);

#[async_trait]
impl WorkspaceContext for Host {
    /// No rollup tier: a test host runs no rebuild worker.
    fn rollup_manifests(
        &self,
    ) -> Option<std::sync::Arc<dyn oxy_airlayer_compat::query::RollupManifests>> {
        None
    }

    fn workspace_path(&self) -> Option<&Path> {
        None
    }
    fn egress_tenant(&self) -> Option<uuid::Uuid> {
        Some(WORKSPACE)
    }
    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        vec![]
    }
    async fn get_connector(&self, _: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        unreachable!("not exercised")
    }
    async fn get_integration(&self, name: &str) -> Result<IntegrationConfig, String> {
        match name {
            "omni" => Ok(IntegrationConfig::Omni {
                base_url: "https://omni.example".into(),
                api_key: "omni-key".into(),
            }),
            "looker" => Ok(IntegrationConfig::Looker {
                base_url: "https://looker.example".into(),
                client_id: "looker-id".into(),
                client_secret: "looker-secret".into(),
            }),
            other => Err(format!("integration '{other}' not found")),
        }
    }
    async fn list_automation_files(&self) -> Result<Vec<PathBuf>, String> {
        Ok(vec![])
    }
    async fn resolve_automation_yaml(&self, _: &str) -> Result<String, crate::WorkspaceReadError> {
        unreachable!("not exercised")
    }
}

/// Records every call and answers with what it was given.
struct FakeOmni {
    answer: Result<OmniTopicAnswer, OmniQueryError>,
    calls: Mutex<Vec<(OmniConnection, OmniTopicQuery)>>,
}

impl FakeOmni {
    fn answering(answer: Result<OmniTopicAnswer, OmniQueryError>) -> Self {
        Self {
            answer,
            calls: Mutex::new(vec![]),
        }
    }
}

#[async_trait]
impl OmniTopicQueries for FakeOmni {
    async fn query_topic(
        &self,
        connection: OmniConnection,
        query: OmniTopicQuery,
    ) -> Result<OmniTopicAnswer, OmniQueryError> {
        self.calls.lock().unwrap().push((connection, query));
        self.answer.clone()
    }
}

struct FakeLooker {
    answer: Result<LookerRows, LookerQueryError>,
    calls: Mutex<Vec<(LookerConnection, LookerExploreQuery)>>,
}

impl FakeLooker {
    fn answering(answer: Result<LookerRows, LookerQueryError>) -> Self {
        Self {
            answer,
            calls: Mutex::new(vec![]),
        }
    }
}

#[async_trait]
impl LookerExploreQueries for FakeLooker {
    async fn query_explore(
        &self,
        connection: LookerConnection,
        query: LookerExploreQuery,
    ) -> Result<LookerRows, LookerQueryError> {
        self.calls.lock().unwrap().push((connection, query));
        self.answer.clone()
    }
}

async fn run(omni: &FakeOmni, looker: &FakeLooker, step: Value) -> Result<Value, String> {
    let ports = StepPorts {
        omni,
        looker,
        rollups: &crate::ports::testing::Unreachable,
    };
    let out = run_automation_step(&Host, ports, step, json!({}), json!({})).await?;
    Ok(serde_json::from_str(&out).expect("step output is JSON"))
}

fn unused_omni() -> FakeOmni {
    FakeOmni::answering(Err(OmniQueryError::Query("not asked".into())))
}

fn unused_looker() -> FakeLooker {
    FakeLooker::answering(Err(LookerQueryError::Query("not asked".into())))
}

fn omni_step() -> Value {
    json!({
        "name": "s", "type": "omni_query", "integration": "omni",
        "topic": "orders", "fields": ["orders.id", "orders.total"], "limit": 5,
    })
}

fn looker_step() -> Value {
    json!({
        "name": "s", "type": "looker_query", "integration": "looker",
        "model": "shop", "explore": "orders", "fields": ["orders.id", "orders.total"],
    })
}

// ── omni_query ──────────────────────────────────────────────────────────────

#[tokio::test]
async fn omni_asks_with_the_integrations_credentials_and_reports_the_sql() {
    let omni = FakeOmni::answering(Ok(OmniTopicAnswer {
        sql: Some("SELECT 1".into()),
        fields: Some(vec!["orders.id".into()]),
    }));
    let looker = unused_looker();
    let out = run(&omni, &looker, omni_step()).await.expect("runs");

    assert_eq!(
        *omni.calls.lock().unwrap(),
        vec![(
            OmniConnection {
                base_url: "https://omni.example".into(),
                api_key: "omni-key".into(),
                egress_tenant: Some(WORKSPACE),
            },
            OmniTopicQuery {
                topic: "orders".into(),
                fields: vec!["orders.id".into(), "orders.total".into()],
                limit: Some(5),
            },
        )]
    );
    assert_eq!(
        out,
        json!({
            "columns": ["orders.id"],
            "rows": [],
            "row_count": 0,
            "sql": "SELECT 1",
            "text": "Omni query executed against topic 'orders'. SQL: SELECT 1",
        })
    );
    assert!(looker.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn omni_without_a_field_list_falls_back_to_the_requested_fields() {
    let omni = FakeOmni::answering(Ok(OmniTopicAnswer::default()));
    let mut step = omni_step();
    step.as_object_mut().unwrap().remove("limit");
    let out = run(&omni, &unused_looker(), step).await.expect("runs");

    assert_eq!(out["columns"], json!(["orders.id", "orders.total"]));
    assert_eq!(out["sql"], "");
    assert_eq!(omni.calls.lock().unwrap()[0].1.limit, None);
}

#[tokio::test]
async fn omni_with_an_empty_field_list_reports_none() {
    let omni = FakeOmni::answering(Ok(OmniTopicAnswer {
        sql: None,
        fields: Some(vec![]),
    }));
    let out = run(&omni, &unused_looker(), omni_step())
        .await
        .expect("runs");
    assert_eq!(out["columns"], json!([]));
}

#[tokio::test]
async fn omni_failures_read_as_before_at_every_stage() {
    let cases = [
        (
            OmniQueryError::Client("bad url".into()),
            "omni client error: bad url",
        ),
        (
            OmniQueryError::QueryBuild("no topic".into()),
            "omni query build error: no topic",
        ),
        (
            OmniQueryError::RequestBuild("no query".into()),
            "omni request build error: no query",
        ),
        (
            OmniQueryError::Query("HTTP 500".into()),
            "omni query failed: HTTP 500",
        ),
    ];
    for (error, expected) in cases {
        let omni = FakeOmni::answering(Err(error));
        let err = run(&omni, &unused_looker(), omni_step())
            .await
            .expect_err("a vendor failure fails the step");
        assert_eq!(err, expected);
    }
}

#[tokio::test]
async fn omni_is_not_asked_when_the_step_is_refused_first() {
    let cases = [
        (
            json!({ "name": "s", "type": "omni_query", "topic": "t", "fields": ["f"] }),
            "omni_query: missing field `integration`".to_string(),
        ),
        (
            json!({ "name": "s", "type": "omni_query", "integration": "omni", "fields": ["f"] }),
            "omni_query: missing field `topic`".to_string(),
        ),
        (
            json!({ "name": "s", "type": "omni_query", "integration": "omni", "topic": "t" }),
            "omni_query: missing field `fields`".to_string(),
        ),
        (
            json!({ "name": "s", "type": "omni_query", "integration": "looker",
                    "topic": "t", "fields": ["f"] }),
            "integration 'looker' is not an Omni integration".to_string(),
        ),
        (
            json!({ "name": "s", "type": "omni_query", "integration": "missing",
                    "topic": "t", "fields": ["f"] }),
            "integration 'missing' not found".to_string(),
        ),
    ];
    for (step, expected) in cases {
        let omni = unused_omni();
        let err = run(&omni, &unused_looker(), step)
            .await
            .expect_err("refused");
        // A body that does not decode is refused when the step is reached, naming
        // the missing key; the typed decode words it, so match on the fragment.
        assert!(err.starts_with(&expected) || err == expected, "{err}");
        assert!(omni.calls.lock().unwrap().is_empty(), "{expected}");
    }
}

// ── looker_query ────────────────────────────────────────────────────────────

#[tokio::test]
async fn looker_asks_with_the_integrations_credentials_and_orders_the_rows() {
    let row = HashMap::from([
        ("orders.total".to_string(), json!(12.5)),
        ("orders.id".to_string(), json!(7)),
    ]);
    let looker = FakeLooker::answering(Ok(vec![row, HashMap::new()]));
    let omni = unused_omni();
    let out = run(&omni, &looker, looker_step()).await.expect("runs");

    assert_eq!(
        *looker.calls.lock().unwrap(),
        vec![(
            LookerConnection {
                base_url: "https://looker.example".into(),
                client_id: "looker-id".into(),
                client_secret: "looker-secret".into(),
            },
            LookerExploreQuery {
                model: "shop".into(),
                explore: "orders".into(),
                fields: vec!["orders.id".into(), "orders.total".into()],
                limit: 10_000,
            },
        )]
    );
    assert_eq!(
        out,
        json!({
            "columns": ["orders.id", "orders.total"],
            "rows": [[7, 12.5], [null, null]],
            "row_count": 2,
            "truncated": false,
        })
    );
    assert!(omni.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn looker_passes_the_steps_own_limit() {
    let looker = FakeLooker::answering(Ok(vec![]));
    let mut step = looker_step();
    step["limit"] = json!(25);
    let out = run(&unused_omni(), &looker, step).await.expect("runs");
    assert_eq!(looker.calls.lock().unwrap()[0].1.limit, 25);
    assert_eq!(out["row_count"], 0);
}

#[tokio::test]
async fn looker_failures_read_as_before_at_every_stage() {
    let cases = [
        (
            LookerQueryError::Client("bad config".into()),
            "looker client error: bad config",
        ),
        (
            LookerQueryError::Query("401 Unauthorized".into()),
            "looker query failed: 401 Unauthorized",
        ),
    ];
    for (error, expected) in cases {
        let looker = FakeLooker::answering(Err(error));
        let err = run(&unused_omni(), &looker, looker_step())
            .await
            .expect_err("a vendor failure fails the step");
        assert_eq!(err, expected);
    }
}

#[tokio::test]
async fn looker_is_not_asked_when_the_step_is_refused_first() {
    let base = json!({ "name": "s", "type": "looker_query", "integration": "looker",
                       "model": "m", "explore": "e", "fields": ["f"] });
    let without = |key: &str| {
        let mut step = base.clone();
        step.as_object_mut().unwrap().remove(key);
        step
    };
    let mut wrong_kind = base.clone();
    wrong_kind["integration"] = json!("omni");
    let cases = [
        (
            without("integration"),
            "looker_query: missing field `integration`",
        ),
        (without("model"), "looker_query: missing field `model`"),
        (without("explore"), "looker_query: missing field `explore`"),
        (without("fields"), "looker_query: missing field `fields`"),
        (wrong_kind, "integration 'omni' is not a Looker integration"),
    ];
    for (step, expected) in cases {
        let looker = unused_looker();
        let err = run(&unused_omni(), &looker, step)
            .await
            .expect_err("refused");
        assert!(err.starts_with(expected) || err == expected, "{err}");
        assert!(looker.calls.lock().unwrap().is_empty(), "{expected}");
    }
}

#[test]
fn connections_never_print_their_secret() {
    let omni = format!(
        "{:?}",
        OmniConnection {
            base_url: "https://omni.example".into(),
            api_key: "omni-key".into(),
            egress_tenant: None,
        }
    );
    let looker = format!(
        "{:?}",
        LookerConnection {
            base_url: "https://looker.example".into(),
            client_id: "looker-id".into(),
            client_secret: "looker-secret".into(),
        }
    );
    assert!(!omni.contains("omni-key"), "{omni}");
    assert!(!looker.contains("looker-secret"), "{looker}");
    assert!(omni.contains("https://omni.example") && looker.contains("looker-id"));
}
