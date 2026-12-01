//! The adapter for `oxy_workspace_health::ports::AlertPoster`: the ops alert
//! as a Slack `chat.postMessage`, through `oxy-slack-client`.
//!
//! `oxy-server` builds it and hands it to the task executor
//! ([`crate::executor::HealthEvalTaskExecutor::alerts`]), which passes it to
//! every eval pass. The domain keeps choosing what to say and to which channel;
//! this only sends.

use async_trait::async_trait;
use oxy_shared::errors::OxyError;
use oxy_slack_client::SlackClient;
use oxy_workspace_health::ports::AlertPoster;

/// Posts the alert with `chat.postMessage`. A transport fault and Slack's
/// `ok: false` both come back as the client's `Err`, so a message that did not
/// land is never reported as sent.
pub struct SlackAlertPoster(SlackClient);

impl SlackAlertPoster {
    /// Against Slack's public Web API.
    pub fn new() -> Self {
        Self(SlackClient::new())
    }
}

impl Default for SlackAlertPoster {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl AlertPoster for SlackAlertPoster {
    async fn post_alert(&self, bot_token: &str, channel: &str, text: &str) -> Result<(), OxyError> {
        self.0
            .chat_post_message(bot_token, channel, text, None)
            .await
            .map(|_| ())
    }
}
