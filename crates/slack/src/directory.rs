//! The driven port [`crate::by_email`] finds a person through: the org's Slack
//! directory, asked by email.
//!
//! A port, not a call to `oxy-slack-client`, because this crate is a domain and
//! the Slack Web API client is infrastructure beside it (domain phase, wave D).
//! The trait and its answer are this crate's own words; the adapter that asks
//! `users.lookupByEmail` lives with its caller, `oxy-api-notifications`
//! (`slack_directory::ClientDirectory`), and is handed in as a required
//! argument, so no lookup can be made without one.
//!
//! Deciding who counts (not deleted, not a bot, not a Slack Connect stranger)
//! stays in [`crate::by_email`]: the adapter only translates Slack's answer.

use async_trait::async_trait;
use oxy_shared::errors::OxyError;

/// Finds a member of an org's Slack workspace by email address.
#[async_trait]
pub trait SlackDirectory: Send + Sync {
    /// The member whose Slack account holds `email`, asked with the org's
    /// `bot_token`. `Err` only for a fault a retry can fix (the transport, a
    /// rate limit, Slack's own fault); every other answer is a
    /// [`DirectoryMatch`].
    async fn find_by_email(&self, bot_token: &str, email: &str)
    -> Result<DirectoryMatch, OxyError>;
}

/// What the directory said about an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectoryMatch {
    /// An account holds the address. It may still be one we never link.
    Member(DirectoryMember),
    /// No account in the workspace holds the address.
    NoMember,
    /// The directory refused for a reason a retry will not change (a missing
    /// scope, a revoked token, …); the refusal code.
    Refused(String),
}

/// The facts about a Slack account that decide whether a person is linked to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryMember {
    /// The Slack user id.
    pub id: String,
    pub deleted: bool,
    pub is_bot: bool,
    /// A Slack Connect user from another organization.
    pub is_stranger: bool,
}
