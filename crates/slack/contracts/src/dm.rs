//! A direct message to a person in their org's Slack.
//!
//! A recipient is reached through their Slack link. A member with no link is
//! looked up by their Oxygen email the first time a DM is asked for, so a
//! person is told in Slack without ever having talked to the bot. The first
//! lookup that fails in a way a retry can fix stops the lookups for the rest of
//! the run ([`SlackDmRun`]), so a throttled token is not asked again.

use async_trait::async_trait;
use uuid::Uuid;

use crate::SlackError;

/// Opens a run of direct messages in an org's Slack.
#[async_trait]
pub trait SlackDirectMessages<Db: Sync>: Send + Sync {
    /// The org's Slack, loaded once for a run that DMs `recipients`. `None`
    /// when the org has not connected Slack.
    async fn open(
        &self,
        db: &Db,
        org_id: Uuid,
        recipients: &[Uuid],
    ) -> Result<Option<Box<dyn SlackDmRun>>, SlackError>;
}

/// One run of direct messages, to the recipients it was opened for.
#[async_trait]
pub trait SlackDmRun: Send + Sync {
    /// DM `user`.
    async fn send(&self, user: Uuid, dm: &SlackDm) -> DmOutcome;
}

/// What a DM says: the fallback text Slack shows in a push and where blocks
/// cannot render, and the Block Kit blocks.
#[derive(Debug, Clone, PartialEq)]
pub struct SlackDm {
    pub text: String,
    pub blocks: serde_json::Value,
}

/// How one DM went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmOutcome {
    Sent,
    /// The person has no Slack account in the org that could be found safely.
    NotLinked,
    /// The lookup or the post failed in a way a retry can fix, or the run
    /// stopped its lookups after one that did. Logged where it happened.
    Failed,
}
