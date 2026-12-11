//! The edges of the feature: what the Slack destination posts, the task a
//! scan queues, and the executor that runs it.
//!
//! The post goes through the Slack domain's `SlackChannels` port, so the
//! destination is handed a poster that records what it was asked to post.
//! The request Slack itself receives is the port's adapter's, pinned in
//! `oxy-api-slack` (`slack_channel_post`).

use std::sync::{Arc, Mutex};

use super::{CHANNEL, HEADING, Row, central_db, claims, due, seed};
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use chrono::Utc;
use entity::workspaces::WorkspaceStatus;
use entity::{organizations, workspaces};
use oxy_api_metric_monitoring::anomaly_notify::executor::{AnomalyNotifyExecutor, SlackChannel};
use oxy_metric_monitoring::notify::{ANOMALY_NOTIFY_KIND, enqueue_if_due};
use oxy_metric_monitoring::notify::{Heading, announce, ledger};
use oxy_metric_monitoring::{NotifyConfig, Severity};
use oxy_slack_contracts::SlackError;
use oxy_slack_contracts::channels::{
    ChannelPostError, ChannelRefusal, SlackChannelPoster, SlackChannels,
};
use sea_orm::ActiveValue::Set;
use sea_orm::{ActiveModelTrait, DatabaseConnection, DbBackend, FromQueryResult, Statement};
use serde_json::{Value, json};
use uuid::Uuid;

/// One post the destination asked for: the channel, the text and the blocks.
type Posted = (String, String, Value);

/// The org's Slack as the port hands it out: records each post, and answers
/// every one with `refusal` when it has one.
#[derive(Clone, Default)]
struct Recorder {
    posts: Arc<Mutex<Vec<Posted>>>,
    refusal: Option<ChannelPostError>,
}

#[async_trait::async_trait]
impl SlackChannelPoster for Recorder {
    async fn post(
        &self,
        channel: &str,
        text: &str,
        blocks: &Value,
    ) -> Result<(), ChannelPostError> {
        self.posts
            .lock()
            .unwrap()
            .push((channel.into(), text.into(), blocks.clone()));
        self.refusal.clone().map_or(Ok(()), Err)
    }
}

fn slack_channel(recorder: &Recorder) -> SlackChannel {
    SlackChannel {
        poster: Box::new(recorder.clone()),
        channel: CHANNEL.into(),
    }
}

/// The `SlackChannels` port for an org that has not connected Slack.
struct NoSlack;

#[async_trait::async_trait]
impl SlackChannels<DatabaseConnection> for NoSlack {
    async fn open(
        &self,
        _: &DatabaseConnection,
        _: Uuid,
    ) -> Result<Option<Box<dyn SlackChannelPoster>>, SlackError> {
        Ok(None)
    }

    fn links_base_url(&self) -> Option<String> {
        None
    }
}

#[tokio::test]
async fn slack_receives_the_message_as_the_orgs_app() {
    let db = central_db().await;
    let workspace = Uuid::new_v4();
    seed(&db, Row::due(workspace, Uuid::new_v4())).await;
    let slack = Recorder::default();

    let heading = Heading {
        workspace_name: "Acme",
        inbox_url: Some("https://app.example.com/acme/workspaces/w/ide/semantic?view=anomalies"),
    };
    let announced = announce(&db, due(workspace), heading, &slack_channel(&slack))
        .await
        .unwrap();

    assert_eq!(announced, 1);
    let posts = slack.posts.lock().unwrap().clone();
    assert_eq!(posts.len(), 1, "{posts:?}");
    let (channel, text, blocks) = &posts[0];
    assert_eq!(channel, CHANNEL);
    assert_eq!(text, "1 new insight in Acme");
    let line = blocks[1]["text"]["text"].as_str().unwrap();
    assert!(line.starts_with("🔴 *Net sales* · store="), "{line}");
    assert!(line.contains("23.4% below expected"), "{line}");
    let footer = blocks[2]["elements"][0]["text"].as_str().unwrap();
    assert!(footer.contains("|Open the Insights Inbox>"), "{footer}");
    assert!(claims(&db, workspace).await[0].delivered);
}

/// A refusal has to fail the delivery and leave the insight due — recorded as
/// sent, it would never be announced. (That Slack's HTTP 200 `ok: false` is a
/// refusal is the adapter's to get right: `oxy-api-slack`'s `slack_channel_post`.)
#[tokio::test]
async fn a_slack_refusal_fails_the_delivery_and_says_what_to_fix() {
    let db = central_db().await;
    let workspace = Uuid::new_v4();
    seed(&db, Row::due(workspace, Uuid::new_v4())).await;
    let slack = Recorder {
        refusal: Some(ChannelPostError {
            refusal: ChannelRefusal::NotInChannel,
            detail: "slack chat.postMessage not ok: not_in_channel".into(),
        }),
        ..Recorder::default()
    };

    let err = announce(&db, due(workspace), HEADING, &slack_channel(&slack))
        .await
        .expect_err("ok:false is a refusal");

    let said = err.to_string();
    assert!(
        said.contains(CHANNEL) && said.contains("invite it"),
        "{said}"
    );
    assert!(claims(&db, workspace).await.is_empty());
    assert!(ledger::anything_due(&db, due(workspace)).await.unwrap());
}

async fn seed_workspace(db: &DatabaseConnection) -> Uuid {
    let now = Utc::now().fixed_offset();
    let org_id = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org_id),
        name: Set("insights-org".into()),
        slug: Set(format!("insights-{}", org_id.simple())),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    let workspace_id = Uuid::new_v4();
    workspaces::ActiveModel {
        id: Set(workspace_id),
        name: Set("insights-ws".into()),
        created_at: Set(now),
        updated_at: Set(now),
        org_id: Set(Some(org_id)),
        status: Set(WorkspaceStatus::Ready),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed workspace");
    workspace_id
}

#[derive(Debug, FromQueryResult)]
struct Queued {
    task_id: String,
    run_id: String,
    source_type: Option<String>,
    payload: Value,
}

async fn queued(db: &DatabaseConnection) -> Vec<Queued> {
    Queued::find_by_statement(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT q.task_id, q.run_id, r.source_type, q.spec->'payload' AS payload \
         FROM agentic_task_queue q JOIN agentic_runs r ON r.id = q.run_id \
         WHERE q.spec->>'kind' = $1",
        [ANOMALY_NOTIFY_KIND.into()],
    ))
    .all(db)
    .await
    .expect("read the queue")
}

fn notify_block() -> NotifyConfig {
    NotifyConfig {
        slack_channel: Some(CHANNEL.into()),
        people: Vec::new(),
        min_severity: Severity::High,
    }
}

/// A scan queues a delivery only when the file asked and there is news. A
/// quiet scan must leave no run behind, or every workspace grows a daily
/// "nothing new" row.
#[tokio::test]
async fn a_scan_queues_a_delivery_only_when_there_is_something_to_say() {
    let (db, _url) = crate::common::fresh_db(crate::common::Schema::All).await;
    let workspace = seed_workspace(&db).await;
    let block = notify_block();

    assert_eq!(
        enqueue_if_due(
            &db,
            &*crate::durable_run_queue::RUN_QUEUE,
            workspace,
            Some(&block)
        )
        .await,
        None
    );
    seed(&db, Row::due(workspace, Uuid::new_v4())).await;
    assert_eq!(
        enqueue_if_due(&db, &*crate::durable_run_queue::RUN_QUEUE, workspace, None).await,
        None,
        "no `notify:` block"
    );
    assert!(queued(&db).await.is_empty());

    let run_id = enqueue_if_due(
        &db,
        &*crate::durable_run_queue::RUN_QUEUE,
        workspace,
        Some(&block),
    )
    .await
    .expect("a due event and a block queue a task");

    let tasks = queued(&db).await;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    assert_eq!(tasks[0].run_id, run_id);
    assert_eq!(tasks[0].task_id, run_id, "a root task carries its run's id");
    assert_eq!(tasks[0].source_type.as_deref(), Some(ANOMALY_NOTIFY_KIND));
    assert_eq!(
        tasks[0].payload,
        json!({
            "workspace_id": workspace,
            "notify": { "slack_channel": CHANNEL, "min_severity": "high" },
        })
    );
}

fn assignment(kind: &str, payload: Value) -> TaskAssignment {
    TaskAssignment {
        task_id: "t".into(),
        parent_task_id: None,
        run_id: "r".into(),
        spec: TaskSpec::Custom {
            kind: kind.into(),
            payload,
        },
        policy: None,
        claim_epoch: agentic_core::NO_CLAIM,
    }
}

#[tokio::test]
async fn the_executor_refuses_what_is_not_its_task() {
    let db = central_db().await;
    let executor = AnomalyNotifyExecutor {
        notices: super::platform_notices(),
        slack: Arc::new(NoSlack),
        db,
    };
    let payload = json!({ "workspace_id": Uuid::new_v4(), "notify": notify_block() });

    let wrong_kind = executor
        .execute(assignment("preagg_cycle", payload))
        .await
        .err()
        .expect("another kind is refused");
    assert!(wrong_kind.contains("preagg_cycle"), "{wrong_kind}");
    let bad_payload = executor
        .execute(assignment(
            ANOMALY_NOTIFY_KIND,
            json!({ "workspace_id": "nope" }),
        ))
        .await
        .err()
        .expect("an unreadable payload is refused");
    assert!(bad_payload.contains("payload"), "{bad_payload}");
}

/// Whatever goes wrong inside the task, the runtime is owed a terminal
/// outcome. A workspace deleted between the scan and the task is the cheapest
/// way to make it go wrong.
#[tokio::test]
async fn a_task_for_a_vanished_workspace_ends_failed_rather_than_hanging() {
    let db = central_db().await;
    let executor = AnomalyNotifyExecutor {
        notices: super::platform_notices(),
        slack: Arc::new(NoSlack),
        db,
    };
    let payload = json!({ "workspace_id": Uuid::new_v4(), "notify": notify_block() });

    let mut task = executor
        .execute(assignment(ANOMALY_NOTIFY_KIND, payload))
        .await
        .expect("a well-formed task starts");
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(30), task.outcomes.recv())
        .await
        .expect("an outcome arrives")
        .expect("the channel carries one");

    assert!(
        matches!(&outcome, TaskOutcome::Failed(why) if why.contains("no longer exists")),
        "{outcome:?}"
    );
}
