//! `AnomalyNotifyExecutor`: runs one `anomaly_notify` `TaskSpec::Custom` on the
//! global-run fleet. Handed to `oxy-app`'s `build_custom_task_registry`
//! through `SurfaceSeams::tasks` ([`super::tasks`]). The mechanism is
//! `internal-docs/agentic-runtime-integration.md` ("One-shot queue work").
//!
//! All this file decides is *where* a workspace's message goes — its org's
//! Slack installation and the channel the payload names, and the people it
//! names (`people.rs`). What is announced, and the claim around it, is
//! `oxy_metric_monitoring::notify`.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::{TaskExecutor, until_cancelled};
use async_trait::async_trait;
use chrono::Utc;
use entity::{organizations, workspaces};
use futures::future::FutureExt;
use oxy_metric_monitoring::notify::{Destination, Due, Heading, SlackMessage, announce};
use oxy_notifications_contracts::platform::PlatformNotices;
use oxy_slack_contracts::channels::{
    ChannelPostError, ChannelRefusal, SlackChannelPoster, SlackChannels,
};
use sea_orm::{DatabaseConnection, EntityTrait};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::people::PeopleInbox;
use oxy_metric_monitoring::notify::{ANOMALY_NOTIFY_KIND, AnomalyNotifyPayload};

pub struct AnomalyNotifyExecutor {
    pub db: DatabaseConnection,
    /// Where the people destination's inbox notices are raised: the
    /// notifications domain's `PlatformNotices` port, through
    /// `TaskDeps::platform_notices`.
    pub notices: Arc<dyn PlatformNotices<DatabaseConnection>>,
    /// Where the Slack destination posts: the Slack domain's `SlackChannels`
    /// port, through `TaskDeps::slack_channels`.
    pub slack: Arc<dyn SlackChannels<DatabaseConnection>>,
}

#[async_trait]
impl TaskExecutor for AnomalyNotifyExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let TaskSpec::Custom { kind, payload } = &assignment.spec else {
            return Err(format!(
                "unexpected spec for AnomalyNotifyExecutor: {:?}",
                assignment.spec
            ));
        };
        if kind != ANOMALY_NOTIFY_KIND {
            return Err(format!("unknown insights-delivery kind: {kind}"));
        }
        let payload: AnomalyNotifyPayload = serde_json::from_value(payload.clone())
            .map_err(|e| format!("bad insights-delivery payload: {e}"))?;

        let (event_tx, event_rx) = mpsc::channel(16);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        let cancel = CancellationToken::new();
        let db = self.db.clone();
        let notices = self.notices.clone();
        let slack = self.slack.clone();
        let stop = cancel.clone();

        tokio::spawn(async move {
            let _ = event_tx
                .send((
                    "anomaly_notify_started".into(),
                    serde_json::json!({ "workspace_id": payload.workspace_id }),
                ))
                .await;
            // A delivery dropped at a stop keeps the claim it was announcing
            // under, as one whose release failed does: the claim goes stale
            // and the next scan announces those insights. That is a second
            // time if the stop fell between a post and its record, as when
            // the record fails (`AnnounceError::Unrecorded`).
            let delivering = outcome_of(&db, notices, slack.as_ref(), &payload);
            let _ = outcome_tx
                .send(until_cancelled(&stop, delivering).await)
                .await;
        });

        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

/// Run the delivery and turn whatever happened into a terminal outcome — a
/// panic included, or the run would sit `running` with nothing left to end it.
async fn outcome_of(
    db: &DatabaseConnection,
    notices: Arc<dyn PlatformNotices<DatabaseConnection>>,
    slack: &dyn SlackChannels<DatabaseConnection>,
    payload: &AnomalyNotifyPayload,
) -> TaskOutcome {
    let workspace_id = payload.workspace_id;
    let result = std::panic::AssertUnwindSafe(deliver(db, notices, slack, payload))
        .catch_unwind()
        .await;
    match result {
        Ok(Ok(answer)) => TaskOutcome::Done {
            answer,
            metadata: Some(serde_json::json!({ "workspace_id": workspace_id })),
        },
        Ok(Err(e)) => TaskOutcome::Failed(e),
        Err(_) => {
            tracing::error!(target: "metric_anomalies", %workspace_id, "insights delivery panicked");
            TaskOutcome::Failed("insights delivery panicked".to_string())
        }
    }
}

/// Announce what is due to every destination the block names: its Slack
/// channel, its people, or both. Each claims on its own, so one failing still
/// lets the other announce; the run fails if either did. The `Ok` text is the
/// run's answer; the `Err` text is what a failed run shows, so each one names
/// what to change.
async fn deliver(
    db: &DatabaseConnection,
    notices: Arc<dyn PlatformNotices<DatabaseConnection>>,
    slack: &dyn SlackChannels<DatabaseConnection>,
    payload: &AnomalyNotifyPayload,
) -> Result<String, String> {
    let workspace = workspaces::Entity::find_by_id(payload.workspace_id)
        .one(db)
        .await
        .map_err(|e| format!("load workspace: {e}"))?
        .ok_or("the workspace no longer exists")?;
    let org_id = workspace
        .org_id
        .ok_or("the workspace belongs to no org, so it has nobody to tell")?;
    let inbox_url = inbox_url(db, slack.links_base_url(), org_id, workspace.id).await;
    let heading = Heading {
        workspace_name: &workspace.name,
        inbox_url: inbox_url.as_deref(),
    };
    let due = Due {
        workspace_id: workspace.id,
        min_severity: payload.notify.min_severity,
        now: Utc::now(),
    };
    let mut said = Vec::new();
    let mut failed = Vec::new();
    if let Some(channel) = &payload.notify.slack_channel {
        match slack_channel(db, slack, org_id, channel).await {
            Ok(to) => match announce(db, due, heading, &to).await {
                Ok(0) => {}
                Ok(events) => said.push(format!("announced {events} insight(s) in {channel}")),
                Err(e) => failed.push(e.to_string()),
            },
            Err(e) => failed.push(e),
        }
    }
    if !payload.notify.people.is_empty() {
        match PeopleInbox::resolve(db, notices, org_id, workspace.id, &payload.notify).await {
            Ok(to) => match announce(db, due, heading, &to).await {
                Ok(0) => {}
                Ok(events) => said.push(format!(
                    "told {} people about {events} insight(s)",
                    to.reach()
                )),
                Err(e) => failed.push(e.to_string()),
            },
            Err(e) => failed.push(e),
        }
    }
    if !failed.is_empty() {
        return Err(failed.join("; "));
    }
    Ok(match said.is_empty() {
        true => "nothing new to announce".to_string(),
        false => said.join("; "),
    })
}

/// The org's Slack, posting to `channel` as the org's Oxygen app.
async fn slack_channel(
    db: &DatabaseConnection,
    slack: &dyn SlackChannels<DatabaseConnection>,
    org_id: Uuid,
    channel: &str,
) -> Result<SlackChannel, String> {
    let poster = slack
        .open(db, org_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or(
            "`.monitor.yml` names a `notify.slack_channel`, but this org has not connected Slack",
        )?;
    Ok(SlackChannel {
        poster,
        channel: channel.to_string(),
    })
}

/// The workspace's Insights Inbox on the main site, when this deployment knows
/// its own address (`base`). The same base the Slack bot links threads with.
async fn inbox_url(
    db: &DatabaseConnection,
    base: Option<String>,
    org_id: Uuid,
    workspace_id: Uuid,
) -> Option<String> {
    let base = base?;
    let slug = organizations::Entity::find_by_id(org_id)
        .one(db)
        .await
        .ok()
        .flatten()?
        .slug;
    // Slack's `<url|label>` has no escape for `|`.
    Some(
        format!("{base}/{slug}/workspaces/{workspace_id}/ide/semantic?view=anomalies")
            .replace('|', ""),
    )
}

/// One channel in an org's Slack, posted to as that org's Oxygen app.
pub struct SlackChannel {
    pub poster: Box<dyn SlackChannelPoster>,
    pub channel: String,
}

#[async_trait]
impl Destination for SlackChannel {
    fn id(&self) -> &str {
        &self.channel
    }

    async fn post(&self, message: &SlackMessage) -> Result<(), String> {
        self.poster
            .post(&self.channel, &message.text, &message.blocks)
            .await
            .map_err(|e| explain(&self.channel, &e))
    }
}

/// Slack's refusals that a person can fix, said as the fix. Anything else is
/// passed through as Slack worded it.
fn explain(channel: &str, error: &ChannelPostError) -> String {
    let fix = match error.refusal {
        ChannelRefusal::NotInChannel => {
            "the Oxygen Slack app is not in that channel; invite it there"
        }
        ChannelRefusal::ChannelNotFound => {
            "Slack knows no such channel for the Oxygen app; check the id, and invite the app if \
             the channel is private"
        }
        ChannelRefusal::IsArchived => "that channel is archived",
        ChannelRefusal::Other => {
            return format!("posting to Slack channel {channel} failed: {error}");
        }
    };
    format!("posting to Slack channel {channel} failed: {fix} ({error})")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the Slack adapter words each refusal (`oxy_api_slack::delivery`).
    fn refused(refusal: ChannelRefusal, code: &str) -> ChannelPostError {
        ChannelPostError {
            refusal,
            detail: format!("slack chat.postMessage not ok: {code}"),
        }
    }

    #[test]
    fn a_refusal_someone_can_fix_says_how() {
        let said = explain(
            "C0123ABCDEF",
            &refused(ChannelRefusal::NotInChannel, "not_in_channel"),
        );
        assert!(
            said.contains("C0123ABCDEF") && said.contains("invite it"),
            "{said}"
        );
        assert!(
            said.ends_with("(slack chat.postMessage not ok: not_in_channel)"),
            "{said}"
        );
    }

    #[test]
    fn any_other_refusal_is_passed_through_as_slack_worded_it() {
        assert_eq!(
            explain(
                "C0123ABCDEF",
                &refused(ChannelRefusal::Other, "ratelimited")
            ),
            "posting to Slack channel C0123ABCDEF failed: slack chat.postMessage not ok: ratelimited"
        );
    }
}
