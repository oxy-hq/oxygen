//! The driven port [`crate::delivery`] posts through: `chat.postMessage`, as
//! the org's bot.
//!
//! A port, not a call to `oxy-slack-client`, for the reason [`crate::directory`]
//! is one: this crate is a domain and the Slack Web API client is
//! infrastructure beside it. The adapter (`oxy_api_slack::delivery::ClientPoster`)
//! is handed in when `oxy-server` builds [`crate::delivery::SlackDelivery`].

use async_trait::async_trait;
use oxy_slack_contracts::channels::ChannelRefusal;

/// Posts a message as the org's bot.
#[async_trait]
pub trait SlackPoster: Send + Sync {
    /// Post `text`, with `blocks`, to `channel` (a channel id, or a user id for
    /// a DM) with the org's `bot_token`, retrying a throttle as the client does.
    async fn post(
        &self,
        bot_token: &str,
        channel: &str,
        text: &str,
        blocks: &serde_json::Value,
    ) -> Result<(), PostFailure>;
}

/// Why a post did not land.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostFailure {
    /// The refusals a person can fix, told apart from the rest.
    pub refusal: ChannelRefusal,
    /// A short, stable name for logs (`not_in_channel`, `rate_limited`, …).
    pub class: &'static str,
    /// The failure as the Slack client words it.
    pub detail: String,
}
