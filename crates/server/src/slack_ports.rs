//! The Slack domain's driver ports over their one implementation
//! (`oxy_slack::delivery::SlackDelivery`, on `oxy-api-slack`'s adapters):
//! the notifications DM, through `TaskDeps::slack_messages` and the
//! notifications boot hooks' inline transport, and insights delivery's
//! channel post, through `TaskDeps::slack_channels`. The one place they are
//! put together; each caller takes the port as a required value (Slack
//! contracts PR1). The database is each caller's own, handed to every call.

use std::sync::Arc;

use oxy_slack_contracts::channels::SlackChannels;
use oxy_slack_contracts::dm::SlackDirectMessages;
use sea_orm::DatabaseConnection;

/// [`SlackDirectMessages`]: a DM to a person in their org's Slack.
pub fn slack_direct_messages() -> Arc<dyn SlackDirectMessages<DatabaseConnection>> {
    Arc::new(oxy_api_slack::delivery::slack_delivery())
}

/// [`SlackChannels`]: a post to a channel in the org's Slack.
pub fn slack_channels() -> Arc<dyn SlackChannels<DatabaseConnection>> {
    Arc::new(oxy_api_slack::delivery::slack_delivery())
}
