//! The Slack domain's driver ports: what another domain asks of an org's
//! Slack, in Slack's own words.
//!
//! - [`dm`]: a direct message to a person, found by their Slack link or, the
//!   first time, by their email ([`dm::SlackDirectMessages`]; the notifications
//!   Slack channel).
//! - [`channels`]: a post to a channel the caller names
//!   ([`channels::SlackChannels`]; insights delivery's channel).
//!
//! Both post as the org's Oxygen app, with the bot token of the org's Slack
//! installation. The one implementation is `oxy_slack::delivery::SlackDelivery`
//! over the Slack core's driven ports; `oxy-server` builds it and hands it to
//! each caller as a required value. The database is each caller's own, handed
//! to every call (the `Db` parameter), so this crate names no database.

pub mod channels;
pub mod dm;

/// A fault reaching the org's Slack installation: loading it, decrypting its
/// token, reading its links. The text is the caller's to report as it is.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SlackError(pub String);
