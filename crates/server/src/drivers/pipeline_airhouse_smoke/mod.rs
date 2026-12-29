//! The app pipeline page path against a **real** Airhouse (pipelines design
//! §5.2–§5.7, §6.1, §8.1): the loader credential, a page, its replay, a
//! `replace` run's swap, a reset's fence, a control task's reset and rewind
//! (the fence epoch equals the Postgres epoch after each), the metadata
//! option under the app writer's one-schema grant, and the sweep of a deleted
//! app's fences.
//!
//! What runs is the production code from the loader down: the
//! `pipeline_page` executor's own credential (`LoaderDsn`, the broker's
//! `mint_for_app_loader`), Airway's `load_page` / `swap_replace_stage`
//! through `AirhouseLoader`, the real state rows and `run_page`. Only the
//! source and the run record are in-memory: the source is an app function
//! (an isolate and a published bundle), and the run record is the kernel
//! queue, neither of which is what these tests are about.
//!
//! `#[ignore]`: CI has no Airhouse. Run them by hand, against the compose
//! stack (`docker compose -f docker-compose.airhouse.yml up -d`, with
//! `AIRHOUSE_IMAGE_TAG` set to the release under test) and a Postgres:
//!
//! ```text
//! OXY_DATABASE_URL=postgresql://postgres:postgres@127.0.0.1:5432/postgres \
//! AIRHOUSE_BASE_URL=http://localhost:8080 AIRHOUSE_ADMIN_TOKEN=airhouse-local-token \
//! AIRHOUSE_WIRE_HOST=localhost AIRHOUSE_WIRE_PORT=5445 \
//!   cargo test -p oxy-server --lib pipeline_airhouse_smoke::<test> -- --ignored --exact --nocapture
//! ```
//!
//! One test per process: the platform pool keeps the first test's database.
//!
//! Each test provisions its own tenant and leaves it (the compose stack is
//! thrown away after).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use agentic_airway::CredentialProvider as _;
use agentic_airway::pages::fence::{AirhouseFence, FenceRaise, PipelineFence};
use agentic_airway::pages::key::PipelineRef;
use agentic_airway::pages::loader::AirhouseLoader;
use agentic_airway::pages::loader::types::{
    LedgerEntry, PageLoad, PageOutcome, ResourceLoad, Schema, StageSwap, SwapOutcome,
};
use agentic_airway::pages::run::{
    Commit, PageDeps, PageEnd, PageFailure, PageJob, PageLoader, PageSource, Pulled, RunEnding,
    RunRecord, RunView, run_page,
};
use agentic_airway::pages::state::load_resource;
use agentic_core::pipeline_manifest::PipelineSpec;
use agentic_core::pipeline_task::PipelinePageTask;
use async_trait::async_trait;
use base64::Engine as _;
use chrono::Utc;
use migration::MigratorTrait;
use sea_orm::{ActiveModelTrait, ActiveValue, Database, DatabaseConnection, DatabaseTransaction};
use serde_json::{Value, json};
use uuid::Uuid;

use super::pipeline_page::LoaderDsn;

const REQUIRED_ENV: [&str; 5] = [
    "OXY_DATABASE_URL",
    "AIRHOUSE_BASE_URL",
    "AIRHOUSE_ADMIN_TOKEN",
    "AIRHOUSE_WIRE_HOST",
    "AIRHOUSE_WIRE_PORT",
];

// ── Fakes: the source and the run record ─────────────────────────────────

#[derive(Default)]
struct Source {
    pages: Mutex<BTreeMap<String, VecDeque<Pulled>>>,
}

impl Source {
    fn push(&self, resource: &str, records: Vec<Value>, cursor: Value, has_more: bool) {
        self.pages
            .lock()
            .unwrap()
            .entry(resource.to_string())
            .or_default()
            .push_back(Pulled {
                records,
                cursor,
                has_more,
            });
    }
}

#[async_trait]
impl PageSource for Source {
    async fn pull(&self, resource: &str, _cursor: Option<&Value>) -> Result<Pulled, PageFailure> {
        self.pages
            .lock()
            .unwrap()
            .get_mut(resource)
            .and_then(VecDeque::pop_front)
            .ok_or_else(|| PageFailure::refuse("no_page", "the fake source ran dry"))
    }
}

struct Runs {
    view: Mutex<RunView>,
    ended: Mutex<Option<RunEnding>>,
    queued: Mutex<Vec<PipelinePageTask>>,
    fail_commit_once: Mutex<bool>,
}

impl Runs {
    fn new(first: &str, run_seq: i64, epoch: i64) -> Self {
        Self {
            view: Mutex::new(RunView {
                live: true,
                run_seq,
                epochs_at_start: BTreeMap::from([(first.to_string(), epoch)]),
                current_resource: Some(first.to_string()),
                current_page_seq: 0,
                pages_done: 0,
                age_secs: 0,
            }),
            ended: Mutex::default(),
            queued: Mutex::default(),
            fail_commit_once: Mutex::new(false),
        }
    }
}

#[async_trait]
impl RunRecord for Runs {
    async fn read(&self, _run_id: Uuid) -> Result<Option<RunView>, String> {
        let mut view = self.view.lock().unwrap().clone();
        view.live = self.ended.lock().unwrap().is_none();
        Ok(Some(view))
    }

    async fn commit_in(&self, _txn: &DatabaseTransaction, c: Commit<'_>) -> Result<bool, String> {
        if std::mem::take(&mut *self.fail_commit_once.lock().unwrap()) {
            return Err("the worker died between the load and the commit".into());
        }
        let mut view = self.view.lock().unwrap();
        view.current_resource = c.current_resource;
        view.current_page_seq = c.current_page_seq;
        view.pages_done += 1;
        if let Some(next) = c.next {
            self.queued.lock().unwrap().push(next);
        }
        Ok(true)
    }

    async fn end(&self, _run_id: Uuid, ending: RunEnding) -> Result<(), String> {
        self.ended.lock().unwrap().get_or_insert(ending);
        Ok(())
    }
}

/// The real loader, keeping what it was last asked to load so a test can
/// hand the same page to Airhouse again.
struct Recording {
    inner: AirhouseLoader,
    last: Mutex<Option<(PageLoad, Schema)>>,
}

#[async_trait]
impl PageLoader for Recording {
    async fn read_ledger(
        &self,
        pipeline: &str,
        resource: &str,
        load_id: &str,
    ) -> Result<Option<LedgerEntry>, String> {
        self.inner.read_ledger(pipeline, resource, load_id).await
    }

    async fn load(&self, page: &PageLoad, schema: &Schema) -> Result<PageOutcome, String> {
        *self.last.lock().unwrap() = Some((page.clone(), schema.clone()));
        self.inner.load(page, schema).await
    }

    async fn swap(&self, swap: &StageSwap, schema: &Schema) -> Result<SwapOutcome, String> {
        self.inner.swap(swap, schema).await
    }
}

// ── The stack ────────────────────────────────────────────────────────────

struct Smoke {
    db: DatabaseConnection,
    workspace_id: Uuid,
    app_id: Uuid,
    dataset: String,
    dsn: Arc<LoaderDsn>,
}

fn env_ready() {
    let missing: Vec<&str> = REQUIRED_ENV
        .iter()
        .copied()
        .filter(|v| std::env::var(v).map(|s| s.is_empty()).unwrap_or(true))
        .collect();
    assert!(
        missing.is_empty(),
        "these tests need a real Airhouse and a Postgres; missing {missing:?} (module docs)"
    );
}

async fn fresh_db() -> DatabaseConnection {
    let url = oxy_test_utils::containers::fresh_db_url("pipeline_smoke").await;
    // The broker reads the tenant row through the process's platform pool,
    // which reads `OXY_DATABASE_URL`. SAFETY: set before the first mint, one
    // test per process (`--test-threads=1`).
    unsafe {
        std::env::set_var("OXY_DATABASE_URL", &url);
        std::env::set_var(
            "OXY_ENCRYPTION_KEY",
            base64::engine::general_purpose::STANDARD.encode([7u8; 32]),
        );
    }
    let db = Database::connect(&url).await.expect("connect");
    migration::Migrator::up(&db, None)
        .await
        .expect("central migrations");
    agentic_runtime::migration::RuntimeMigrator::up(&db, None)
        .await
        .expect("runtime migrations");
    agentic_airway::extension::AirwayMigrator::up(&db, None)
        .await
        .expect("airway migrations");
    airhouse::migration::up(&db)
        .await
        .expect("airhouse migrations");
    db
}

async fn seed_workspace(db: &DatabaseConnection) -> Uuid {
    use entity::organizations;
    use entity::workspaces::{self, WorkspaceStatus};
    let now = Utc::now().fixed_offset();
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(org_id),
        name: ActiveValue::Set("Acme smoke".into()),
        slug: ActiveValue::Set(format!("acme-{}", org_id.simple())),
        logo: ActiveValue::NotSet,
        logo_content_type: ActiveValue::NotSet,
        created_at: ActiveValue::Set(now),
        updated_at: ActiveValue::Set(now),
    }
    .insert(db)
    .await
    .expect("seed org");
    let workspace_id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: ActiveValue::Set(workspace_id),
        name: ActiveValue::Set("acme".into()),
        git_namespace_id: ActiveValue::Set(None),
        git_remote_url: ActiveValue::Set(None),
        created_at: ActiveValue::Set(now),
        updated_at: ActiveValue::Set(now),
        path: ActiveValue::Set(None),
        last_opened_at: ActiveValue::Set(None),
        created_by: ActiveValue::Set(None),
        org_id: ActiveValue::Set(Some(org_id)),
        status: ActiveValue::Set(WorkspaceStatus::Ready),
        error: ActiveValue::Set(None),
        monthly_vlm_budget_micros: ActiveValue::Set(None),
        current_revision_id: ActiveValue::Set(None),
        default_branch: ActiveValue::Set(None),
        repo_subdir: ActiveValue::Set(None),
        default_branch_attempted_at: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed workspace");
    workspace_id
}

impl Smoke {
    async fn new(app_slug: &str) -> Self {
        env_ready();
        oxy_platform::ProcessPlatformDb::install();
        let db = fresh_db().await;
        let workspace_id = seed_workspace(&db).await;
        let client = airhouse::AirhouseAdminClient::new(
            std::env::var("AIRHOUSE_BASE_URL").unwrap(),
            std::env::var("AIRHOUSE_ADMIN_TOKEN").unwrap(),
        );
        airhouse::TenantProvisioner::new(
            db.clone(),
            client,
            Arc::new(oxy_platform::ProcessPlatformDb),
        )
        .provision(
            workspace_id,
            format!("acme-smoke-{}", workspace_id.simple()),
        )
        .await
        .expect("provision a tenant");
        let dataset =
            oxy_custom_apps::app_migrations::airhouse_rules::airhouse_schema_for(app_slug)
                .expect("a schema for the slug");
        let dsn = Arc::new(LoaderDsn {
            workspace_id,
            app_slug: app_slug.to_string(),
            schema: dataset.clone(),
        });
        Self {
            db,
            workspace_id,
            app_id: Uuid::new_v4(),
            dataset,
            dsn,
        }
    }

    async fn loader(&self) -> Recording {
        let dsn = self.dsn.connection_string().await.expect("loader DSN");
        Recording {
            inner: AirhouseLoader::new(&dsn, &self.dataset, self.dsn.clone()),
            last: Mutex::default(),
        }
    }

    fn fence(&self) -> AirhouseFence {
        AirhouseFence::new(&self.dataset, self.dsn.clone())
    }

    /// A client on the loader's own credential.
    async fn as_loader(&self) -> tokio_postgres::Client {
        connect(&self.dsn.connection_string().await.unwrap()).await
    }

    /// A client on a tenant Admin credential, for the DuckLake catalog.
    async fn as_admin(&self) -> tokio_postgres::Client {
        let broker = airhouse::token_broker().expect("broker");
        let endpoint = airhouse::wire_endpoint().expect("wire endpoint");
        let cred = broker
            .mint_for_system(
                self.workspace_id,
                airhouse::SystemPurpose::AgenticBackground,
                airhouse::UserRole::Admin,
                airhouse::DEFAULT_INTERNAL_TTL,
            )
            .await
            .expect("admin mint");
        connect(&oxy_workspace_runtime::connector::pg_wire_dsn(
            &cred.username,
            &cred.password,
            &endpoint.host,
            endpoint.port,
            &cred.tenant,
        ))
        .await
    }

    async fn count(&self, table: &str) -> i64 {
        let c = self.as_loader().await;
        scalar(
            &c,
            &format!(
                "SELECT CAST(count(*) AS VARCHAR) FROM \"{}\".\"{table}\"",
                self.dataset
            ),
        )
        .await
        .expect("count")
        .parse()
        .unwrap()
    }

    async fn table_exists(&self, schema: &str, table: &str) -> bool {
        let c = self.as_loader().await;
        scalar(
            &c,
            &format!(
                "SELECT CAST(count(*) AS VARCHAR) FROM information_schema.tables \
                 WHERE table_schema = '{schema}' AND table_name = '{table}'"
            ),
        )
        .await
        .unwrap()
            == "1"
    }

    /// The DuckLake table id of `table` in the dataset: what a table watch
    /// keys on (`table_watch::track`).
    async fn table_id(&self, table: &str) -> Option<i64> {
        let meta = format!(
            "__ducklake_metadata_{}",
            airhouse::ducklake_catalog().unwrap_or_else(|| "lake".into())
        );
        let c = self.as_admin().await;
        scalar(
            &c,
            &format!(
                "SELECT CAST(t.table_id AS VARCHAR) FROM \"{meta}\".ducklake_table t \
                 JOIN \"{meta}\".ducklake_schema s ON s.schema_id = t.schema_id \
                 WHERE s.schema_name = '{}' AND t.table_name = '{table}' \
                   AND t.end_snapshot IS NULL AND s.end_snapshot IS NULL",
                self.dataset
            ),
        )
        .await
        .map(|s| s.parse().unwrap())
    }

    fn task(
        &self,
        pipeline: &str,
        resource: &str,
        run_id: Uuid,
        page_seq: u32,
        epoch: i64,
    ) -> PipelinePageTask {
        PipelinePageTask {
            app_id: self.app_id,
            env: "production".into(),
            pipeline: pipeline.into(),
            run_id,
            resource: resource.into(),
            chunk: 0,
            page_seq,
            epoch,
        }
    }

    async fn run(
        &self,
        spec: &PipelineSpec,
        (source, loader, runs): (&Source, &Recording, &Runs),
        task: &PipelinePageTask,
    ) -> PageEnd {
        let deps = PageDeps {
            db: &self.db,
            source,
            loader,
            runs,
        };
        let job = PageJob {
            workspace_id: self.workspace_id,
            task,
            spec,
        };
        run_page(&deps, &job).await
    }
}

async fn connect(dsn: &str) -> tokio_postgres::Client {
    let (client, conn) = tokio_postgres::connect(dsn, tokio_postgres::NoTls)
        .await
        .expect("connect to Airhouse");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    client
}

async fn scalar(c: &tokio_postgres::Client, sql: &str) -> Option<String> {
    for m in c
        .simple_query(sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e:?}"))
    {
        if let tokio_postgres::SimpleQueryMessage::Row(r) = m {
            return r.get(0).map(str::to_string);
        }
    }
    None
}

async fn try_exec(c: &tokio_postgres::Client, sql: &str) -> Result<(), String> {
    c.batch_execute(sql)
        .await
        .map_err(|e| match e.as_db_error() {
            Some(db) => db.message().to_string(),
            None => e.to_string(),
        })
}

fn spec(resources: Value) -> PipelineSpec {
    serde_json::from_value(json!({ "source": "pull-acme", "resources": resources })).unwrap()
}

fn rows(ids: std::ops::Range<i64>) -> Vec<Value> {
    ids.map(|i| json!({ "id": i, "name": format!("item {i}"), "tags": [ { "t": "a" } ] }))
        .collect()
}

mod control;
mod fence_sweep;
mod pages;
