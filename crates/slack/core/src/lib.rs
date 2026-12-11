//! Slack's domain half that more than one context needs.
//!
//! - `config`: whether the integration is on, and its app credentials, read
//!   once from the environment.
//! - `installations`: an org's Slack installation, including the bot token
//!   (kept in the org's secrets).
//! - `user_links`: which Slack user a person is, per installation.
//! - `by_email`: link a person to their org's Slack by email, so a
//!   notification can DM someone who has never talked to the bot.
//! - `directory`: the port `by_email` asks Slack through; the caller hands in
//!   the adapter.
//! - The bot token is kept and read through the kernel's
//!   `oxy_shared::org_secrets::OrgSecretStore` port (the org's secrets); the
//!   caller hands in the implementation. The database is handed in too: every
//!   read and write here takes the caller's `DatabaseConnection`.
//! - `delivery`: the one implementation of the driver ports in
//!   `oxy-slack-contracts`, a DM to a person and a post to a channel, over the
//!   ports above and `poster`.
//! - `poster`: the port `delivery` posts through (`chat.postMessage`); the
//!   adapter is `oxy-api-slack`'s.
//!
//! The Slack bot and its routes (`oxy-api-slack`) read these modules directly.
//! The other domains that tell people things through Slack, notifications'
//! DM and insights delivery's channel post, reach it only through the driver
//! ports, which `oxy-server` hands them. See internal-docs/domain-boundaries.md.

pub mod by_email;
pub mod config;
pub mod delivery;
pub mod directory;
pub mod installations;
pub mod poster;
pub mod user_links;
