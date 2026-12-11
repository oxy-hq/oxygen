//! The Slack driver ports' one implementation ([`SlackDelivery`]): a DM to a
//! person (`oxy_slack_contracts::dm`, [`dm`]) and a post to a channel
//! (`oxy_slack_contracts::channels`, [`channels`]), both as the org's bot.
//!
//! It reaches the outside only through driven ports: the org's secrets for
//! the bot token (the kernel's [`OrgSecretStore`]), the directory for the
//! first-time lookup by email ([`SlackDirectory`]) and `chat.postMessage`
//! ([`SlackPoster`]). `oxy-server` builds it over `oxy-api-slack`'s adapters
//! and hands it to the notifications and insights-delivery executors.

use std::sync::Arc;

use crate::directory::SlackDirectory;
use crate::poster::SlackPoster;
use oxy_shared::org_secrets::OrgSecretStore;

pub mod channels;
pub mod dm;

/// The org's Slack, for the domains that tell people things through it.
pub struct SlackDelivery {
    pub secrets: Arc<dyn OrgSecretStore>,
    pub directory: Arc<dyn SlackDirectory>,
    pub poster: Arc<dyn SlackPoster>,
}
