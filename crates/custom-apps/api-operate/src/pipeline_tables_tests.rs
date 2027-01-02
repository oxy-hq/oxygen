use serde_json::json;

use super::*;

fn query(q: &str) -> TablesQuery {
    serde_urlencoded::from_str(q).unwrap()
}

#[test]
fn the_query_defaults_to_every_resource_no_keys_and_the_cap() {
    let ask = query("").ask().unwrap();
    assert_eq!(
        ask,
        TablesAsk {
            resources: vec![],
            keys: false,
            offset: 0,
            limit: KEY_PAGE_CAP,
        }
    );
}

#[test]
fn resources_are_comma_separated_sorted_and_deduplicated() {
    let ask = query("resources=slack,%20github,slack,&keys=true&offset=20&limit=5")
        .ask()
        .unwrap();
    assert_eq!(ask.resources, vec!["github", "slack"]);
    assert!(ask.keys);
    assert_eq!((ask.offset, ask.limit), (20, 5));
}

/// The row cap: a page is at most 10,000 key values, and never empty.
#[test]
fn a_limit_outside_the_cap_is_refused() {
    for q in ["limit=0", "limit=10001"] {
        let err = query(q).ask().expect_err(q);
        assert_eq!(
            (err.status, err.code),
            (StatusCode::BAD_REQUEST, "invalid_page")
        );
    }
    assert!(query("limit=10000").ask().is_ok());
}

/// Free SQL is not a parameter: an unknown query key is refused.
#[test]
fn the_query_takes_no_sql() {
    let parsed = serde_urlencoded::from_str::<TablesQuery>("sql=SELECT%201");
    assert!(parsed.is_err());
}

fn sample() -> PipelineTables {
    PipelineTables {
        pipeline: "github".into(),
        environment: "dev-pilot".into(),
        schema: "app_acme__dev_pilot".into(),
        resources: vec![ResourceTables {
            name: "issues".into(),
            disposition: "merge".into(),
            tables: vec![TableRead {
                schema: "app_acme__dev_pilot".into(),
                table: "issues".into(),
                kind: TableKind::Root,
                key: vec!["id".into()],
                missing: false,
                rows: Some(3),
                distinct_keys: Some(2),
                duplicate_keys: Some(1),
                duplicates: vec![DuplicateKey {
                    key: vec![Some("7".into())],
                    rows: 2,
                }],
                duplicates_truncated: false,
                keys: Some(KeyPage {
                    offset: 0,
                    limit: 10_000,
                    values: vec![vec![Some("7".into())], vec![Some("8".into())]],
                    truncated: false,
                }),
            }],
        }],
    }
}

#[test]
fn the_answer_is_camel_case_and_counts_the_values_it_returns() {
    let t = sample();
    assert_eq!(t.values_returned(), 3, "one duplicate and two keys");
    let v = serde_json::to_value(&t).unwrap();
    assert_eq!(v["resources"][0]["tables"][0]["distinctKeys"], json!(2));
    assert_eq!(v["resources"][0]["tables"][0]["kind"], json!("root"));
    assert_eq!(
        v["resources"][0]["tables"][0]["keys"]["values"],
        json!([["7"], ["8"]])
    );
}

// ── the doors, before any read ────────────────────────────────────────────

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use entity::apps;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::custom_apps_agent_fixture as fixture;

/// Controls that count every call and answer none: the doors must refuse
/// before the root is asked.
#[derive(Default)]
struct Counting(AtomicUsize);

impl Counting {
    fn refused(&self) -> Result<PipelineTables, ControlRefusal> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(ControlRefusal::new(
            StatusCode::IM_A_TEAPOT,
            "asked",
            "asked",
        ))
    }
}

#[async_trait]
impl PipelineControls for Counting {
    async fn ask(
        &self,
        _: &DatabaseConnection,
        _: &apps::Model,
        _: &AppEnvironment,
        _: &str,
        _: crate::pipelines::ControlAsk,
    ) -> Result<crate::pipelines::ControlAccepted, ControlRefusal> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(ControlRefusal::new(
            StatusCode::IM_A_TEAPOT,
            "asked",
            "asked",
        ))
    }

    async fn run(
        &self,
        _: &DatabaseConnection,
        _: &apps::Model,
        _: &AppEnvironment,
        _: &str,
    ) -> Result<crate::pipelines::RunAccepted, ControlRefusal> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(ControlRefusal::new(
            StatusCode::IM_A_TEAPOT,
            "asked",
            "asked",
        ))
    }

    async fn status(
        &self,
        _: &DatabaseConnection,
        _: &apps::Model,
        _: &AppEnvironment,
        _: Option<&str>,
    ) -> Result<Vec<crate::pipeline_status::PipelineStatus>, ControlRefusal> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(ControlRefusal::new(
            StatusCode::IM_A_TEAPOT,
            "asked",
            "asked",
        ))
    }

    async fn tables(
        &self,
        _: &DatabaseConnection,
        _: &apps::Model,
        _: &AppEnvironment,
        _: &str,
        _: TablesAsk,
    ) -> Result<PipelineTables, ControlRefusal> {
        self.refused()
    }
}

/// The route with these doors; the status and code of its refusal.
async fn refused_with(
    actor: RequestActor,
    marker: Option<Extension<AppPublishTokenAuth>>,
    query: TablesQuery,
) -> ((StatusCode, &'static str), usize) {
    let controls = Arc::new(Counting::default());
    let port: Arc<dyn PipelineControls> = controls.clone();
    let path = Path((
        Uuid::new_v4(),
        "dev-trial".to_string(),
        "support".to_string(),
    ));
    let refused = get_pipeline_tables((actor, State(port)), marker, path, Query(query))
        .await
        .err()
        .expect("refused");
    let (status, code) = match refused {
        PipelineRouteError::Scope(e) => (e.status, e.code),
        PipelineRouteError::Refused(e) => (e.status, e.code),
    };
    ((status, code), controls.0.load(Ordering::SeqCst))
}

#[tokio::test]
async fn a_publish_token_is_refused_and_nothing_is_read() {
    let marker = AppPublishTokenAuth {
        token_id: Uuid::new_v4(),
        app_id: None,
        machine_identity: None,
    };
    let (refusal, asked) = refused_with(
        fixture::actor(None),
        Some(Extension(marker)),
        TablesQuery::default(),
    )
    .await;
    assert_eq!(refusal, (StatusCode::FORBIDDEN, "publish_token_refused"));
    assert_eq!(asked, 0);
}

/// A sandbox agent token is refused, its own sandbox included: reading what a
/// pipeline landed is staff's, not the sandbox loop's.
#[tokio::test]
async fn a_sandbox_agent_token_is_refused_and_nothing_is_read() {
    let (org, app, workspace) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let credential = fixture::credential(Uuid::new_v4(), org, app, workspace);
    let (refusal, asked) = refused_with(
        fixture::actor(Some(credential)),
        None,
        TablesQuery::default(),
    )
    .await;
    assert_eq!(refusal, (StatusCode::FORBIDDEN, "sandbox_token_refused"));
    assert_eq!(asked, 0);
}

/// A page over the cap is refused before the caller is even admitted.
#[tokio::test]
async fn a_page_over_the_cap_is_refused_and_nothing_is_read() {
    let over = TablesQuery {
        limit: Some(KEY_PAGE_CAP + 1),
        ..TablesQuery::default()
    };
    let (refusal, asked) = refused_with(fixture::actor(None), None, over).await;
    assert_eq!(refusal, (StatusCode::BAD_REQUEST, "invalid_page"));
    assert_eq!(asked, 0);
}
