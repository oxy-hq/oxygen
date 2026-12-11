//! A post to a channel in an org's Slack, as the org's Oxygen app.

use async_trait::async_trait;
use uuid::Uuid;

use crate::SlackError;

/// Opens an org's Slack for posting to its channels.
#[async_trait]
pub trait SlackChannels<Db: Sync>: Send + Sync {
    /// The org's Slack. `None` when the org has not connected Slack.
    async fn open(
        &self,
        db: &Db,
        org_id: Uuid,
    ) -> Result<Option<Box<dyn SlackChannelPoster>>, SlackError>;

    /// The address the Slack integration links back to the app with, when the
    /// integration is configured on this deployment.
    fn links_base_url(&self) -> Option<String>;
}

/// The org's Slack, posting as its Oxygen app.
#[async_trait]
pub trait SlackChannelPoster: Send + Sync {
    /// Post `text`, with `blocks`, to `channel`.
    async fn post(
        &self,
        channel: &str,
        text: &str,
        blocks: &serde_json::Value,
    ) -> Result<(), ChannelPostError>;
}

/// Why a post did not land. `detail` is Slack's refusal (or the transport
/// fault) as the Slack client words it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{detail}")]
pub struct ChannelPostError {
    pub refusal: ChannelRefusal,
    pub detail: String,
}

/// The refusals a person can fix, told apart from the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelRefusal {
    /// The app is not a member of the channel.
    NotInChannel,
    /// No such channel for this app, or a private one it is not in.
    ChannelNotFound,
    /// The channel is archived.
    IsArchived,
    /// Anything else: a throttle, a revoked token, the transport, ….
    Other,
}
