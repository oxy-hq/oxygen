//! The queued chat run's fixture — no tests of its own, and nothing of this
//! crate's: one org, user and workspace, a chat seeded the way `queue_chat`
//! seeds it, and what an attempt reports. Used by this group's
//! `queued_chat_run`, by `oxy-api-custom-apps`' `recovery_requester_record`
//! (the cases that drive only the recovery resolver, which is that crate's),
//! and by `oxy-server`'s `queued_chat_recovery` (the cases that drive the chat
//! executor and that resolver together): a surface may not depend on another,
//! not even for tests (`internal-docs/domain-boundaries.md` S3; depth E6, 5/5).
//! Each `#[path]`-includes it, so what it names under `crate::` (`common`,
//! `compile_dispatcher`, `no_monitoring`) each group provides.

use std::time::Duration;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::TaskOutcome;
use agentic_pipeline::platform::Requester;
use agentic_pipeline::queued_run::{QueuedAnalyticsRun, chat_run_spec, seed_queued_analytics_run};
use agentic_pipeline::run_execution::get_run_execution;
use entity::{organizations, users, workspaces};
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use serde_json::Value;
use uuid::Uuid;

use crate::common::{Schema, fresh_db};

pub(crate) const AGENT: &str = "sales";

/// The host ports every context and resolver here is built with.
pub(crate) static HOST: std::sync::LazyLock<oxy_workspace_runtime::runtime_host::RuntimeHost> =
    std::sync::LazyLock::new(|| {
        oxy_workspace_runtime::runtime_host::RuntimeHost::new(
            oxy_workspace_runtime::runtime_host::RuntimeHostParts {
                compile: oxy_compile_runtime::reconcile::enqueue::compile_host(
                    std::sync::Arc::new(
                        agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
                    ),
                ),
                dispatcher: std::sync::Arc::new(
                    crate::compile_dispatcher::OxyCompileDispatcherFactory {
                        queue: std::sync::Arc::new(
                            agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
                        ),
                    },
                ),
                monitoring: crate::no_monitoring::adapters(),
                revisions: oxy_compile_runtime::compiled_revisions(),
                pool_ceiling: oxy_surface_core::config::BootConfig::current()
                    .airhouse_pool
                    .ceiling(),
                workspace_opener: crate::workspace_ports::workspace_opener(),
                local_duckdb: crate::workspace_ports::local_duckdb(),
                feature_flags: crate::workspace_ports::feature_flags(),
                metric_usage: crate::workspace_ports::metric_usage(),
            },
        )
    });

pub(crate) struct Fixture {
    pub(crate) db: DatabaseConnection,
    pub(crate) workspace_id: Uuid,
    pub(crate) user_id: Uuid,
    pub(crate) _dir: tempfile::TempDir,
}

/// One org, one user, one workspace on disk with an agent that names no usable
/// model.
pub(crate) async fn fixture() -> Fixture {
    let (db, _url) = fresh_db(Schema::All).await;
    let user_id = Uuid::new_v4();
    users::ActiveModel {
        id: ActiveValue::Set(user_id),
        email: ActiveValue::Set(Some(format!("chat-{user_id}@example.com"))),
        name: ActiveValue::Set("Chat".into()),
        picture: ActiveValue::Set(None),
        email_verified: ActiveValue::Set(true),
        ..Default::default()
    }
    .insert(&db)
    .await
    .expect("seed user");
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(org_id),
        name: ActiveValue::Set("Chat Org".into()),
        slug: ActiveValue::Set(format!("chat-org-{org_id}")),
        ..Default::default()
    }
    .insert(&db)
    .await
    .expect("seed org");
    let dir = tempfile::tempdir().expect("workspace dir");
    std::fs::write(dir.path().join("config.yml"), "databases: []\nmodels: []\n")
        .expect("write config.yml");
    std::fs::write(
        dir.path().join(format!("{AGENT}.agentic.yml")),
        "llm:\n  ref: none\n",
    )
    .expect("write the agent");
    let workspace_id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: ActiveValue::Set(workspace_id),
        name: ActiveValue::Set(format!("chat-{workspace_id}")),
        org_id: ActiveValue::Set(Some(org_id)),
        path: ActiveValue::Set(Some(dir.path().to_string_lossy().to_string())),
        ..Default::default()
    }
    .insert(&db)
    .await
    .expect("seed workspace");
    Fixture {
        db,
        workspace_id,
        user_id,
        _dir: dir,
    }
}

pub(crate) fn requester(f: &Fixture, role: Option<&str>) -> Requester {
    Requester {
        user_id: f.user_id,
        role: role.map(str::to_string),
    }
}

/// A chat as the start seeds it: the run with its requester, its extension
/// row, one `queued` Global entry of the chat kind.
pub(crate) async fn queued_chat(f: &Fixture, who: Option<&Requester>) -> String {
    let run = QueuedAnalyticsRun {
        run_id: Uuid::new_v4().to_string(),
        workspace_id: f.workspace_id,
        agent_id: AGENT.into(),
        question: "how did the stores do?".into(),
        thread_id: None,
        thinking_mode: Default::default(),
        metadata: who
            .map(|r| (Requester::KEY.to_string(), r.to_metadata()))
            .into_iter()
            .collect(),
        spec: chat_run_spec(),
    };
    seed_queued_analytics_run(&f.db, &run)
        .await
        .expect("seed the chat");
    run.run_id
}

pub(crate) async fn report(mut task: ExecutingTask) -> (Vec<(String, Value)>, TaskOutcome) {
    let outcome = tokio::time::timeout(Duration::from_secs(30), task.outcomes.recv())
        .await
        .expect("the attempt reports within the deadline")
        .expect("an attempt always reports an outcome");
    let mut events = Vec::new();
    while let Ok(event) = task.events.try_recv() {
        events.push(event);
    }
    (events, outcome)
}

pub(crate) async fn began(db: &DatabaseConnection, run_id: &str) -> bool {
    get_run_execution(db, run_id)
        .await
        .unwrap()
        .expect("extension row")
        .started_at
        .is_some()
}

/// No warehouse, no LLM: one inline step.
pub(crate) const GREET: &str = r#"
name: greet
tasks:
  - name: greeting
    type: formatter
    template: "hello"
"#;
