//! The adapter for `oxy_cameras::service::alerts::AlertSender`: a camera
//! alert as a Slack `chat.postMessage`, through `oxy-slack-client`.
//!
//! Here, in the composition root, only until the camera surface crate
//! (`oxy-api-cameras`, domain phase wave D) exists: the adapter belongs in the
//! domain's surface crate, and moves there with the camera routes. `oxy-server`
//! hands it to the alerter (`commands::serve_background`) and to the operator
//! routes (`router::workspace`, for `POST /fleet/test-alert`).

use std::sync::Arc;

use async_trait::async_trait;
use oxy_cameras::service::alerts::AlertSender;
use oxy_shared::errors::OxyError;
use oxy_slack_client::SlackClient;

/// Posts with `chat.postMessage`. A transport fault and Slack's `ok: false`
/// both come back as the client's `Err`, so a post that did not land is never
/// reported as delivered.
pub(crate) struct SlackAlertSender(SlackClient);

#[async_trait]
impl AlertSender for SlackAlertSender {
    async fn post_alert(&self, bot_token: &str, channel: &str, text: &str) -> Result<(), OxyError> {
        self.0
            .chat_post_message(bot_token, channel, text, None)
            .await
            .map(|_| ())
    }
}

/// The sender both camera call sites take, against Slack's public Web API.
pub(crate) fn sender() -> Arc<dyn AlertSender> {
    Arc::new(SlackAlertSender(SlackClient::new()))
}
