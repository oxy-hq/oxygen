//! The Slack core's delivery adapters, and the delivery they build
//! (Slack contracts PR1).
//!
//! `oxy_slack::delivery::SlackDelivery` is the one implementation of the
//! driver ports in `oxy-slack-contracts`: the notifications DM and insights
//! delivery's channel post. It reaches Slack through the core's driven ports,
//! and these are their adapters over `oxy-slack-client`: `users.lookupByEmail`
//! ([`ClientDirectory`]) and `chat.postMessage` ([`ClientPoster`]), plus the
//! org secrets this crate already keeps the bot token in. `oxy-server` builds
//! the delivery with [`slack_delivery`] and hands it to each caller.
//!
//! The adapters only translate Slack's answers: who may be linked is decided
//! in `oxy_slack::by_email`, and what a refusal means to a person by the caller.

use std::sync::Arc;

use async_trait::async_trait;
use oxy_shared::errors::OxyError;
use oxy_slack::delivery::SlackDelivery;
use oxy_slack::directory::{DirectoryMatch, DirectoryMember, SlackDirectory};
use oxy_slack::poster::{PostFailure, SlackPoster};
use oxy_slack_client::{EmailLookup, SendError, SlackClient, SlackPost};
use oxy_slack_contracts::channels::ChannelRefusal;

use crate::services::org_secrets::PlatformOrgSecrets;

/// The delivery over this crate's adapters, on the process-wide Slack client.
pub fn slack_delivery() -> SlackDelivery {
    slack_delivery_on(SlackClient::new())
}

/// [`slack_delivery`] on `client`: a mock server's, in tests.
pub fn slack_delivery_on(client: SlackClient) -> SlackDelivery {
    SlackDelivery {
        secrets: Arc::new(PlatformOrgSecrets),
        directory: Arc::new(ClientDirectory(client.clone())),
        poster: Arc::new(ClientPoster(client)),
    }
}

/// `users.lookupByEmail`.
pub struct ClientDirectory(pub SlackClient);

#[async_trait]
impl SlackDirectory for ClientDirectory {
    async fn find_by_email(
        &self,
        bot_token: &str,
        email: &str,
    ) -> Result<DirectoryMatch, OxyError> {
        self.0
            .users_lookup_by_email(bot_token, email)
            .await
            .map(directory_match)
    }
}

fn directory_match(answer: EmailLookup) -> DirectoryMatch {
    match answer {
        EmailLookup::Found(u) => DirectoryMatch::Member(DirectoryMember {
            id: u.id,
            deleted: u.deleted,
            is_bot: u.is_bot,
            is_stranger: u.is_stranger,
        }),
        EmailLookup::NotFound => DirectoryMatch::NoMember,
        EmailLookup::Refused(code) => DirectoryMatch::Refused(code),
    }
}

/// `chat.postMessage`, retrying a throttle as `SlackClient::send` does.
pub struct ClientPoster(pub SlackClient);

#[async_trait]
impl SlackPoster for ClientPoster {
    async fn post(
        &self,
        bot_token: &str,
        channel: &str,
        text: &str,
        blocks: &serde_json::Value,
    ) -> Result<(), PostFailure> {
        let post = SlackPost::new(channel, text).with_blocks(blocks.clone());
        self.0
            .send(bot_token, &post)
            .await
            .map(|_| ())
            .map_err(|e| post_failure(&e))
    }
}

fn post_failure(error: &SendError) -> PostFailure {
    let refusal = match error {
        SendError::NotInChannel => ChannelRefusal::NotInChannel,
        SendError::ChannelNotFound => ChannelRefusal::ChannelNotFound,
        SendError::IsArchived => ChannelRefusal::IsArchived,
        _ => ChannelRefusal::Other,
    };
    PostFailure {
        refusal,
        class: error.class(),
        detail: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_slack_client::LookupUser;

    #[test]
    fn every_slack_answer_keeps_its_meaning() {
        let user = LookupUser {
            id: "U1".into(),
            deleted: true,
            is_bot: false,
            is_stranger: true,
        };
        assert_eq!(
            directory_match(EmailLookup::Found(user)),
            DirectoryMatch::Member(DirectoryMember {
                id: "U1".into(),
                deleted: true,
                is_bot: false,
                is_stranger: true,
            })
        );
        assert_eq!(
            directory_match(EmailLookup::NotFound),
            DirectoryMatch::NoMember
        );
        assert_eq!(
            directory_match(EmailLookup::Refused("missing_scope".into())),
            DirectoryMatch::Refused("missing_scope".into())
        );
    }

    #[test]
    fn the_refusals_a_person_can_fix_are_told_apart_and_worded_as_slack_did() {
        assert_eq!(
            post_failure(&SendError::NotInChannel),
            PostFailure {
                refusal: ChannelRefusal::NotInChannel,
                class: "not_in_channel",
                detail: "slack chat.postMessage not ok: not_in_channel".into(),
            }
        );
        assert_eq!(
            post_failure(&SendError::ChannelNotFound).refusal,
            ChannelRefusal::ChannelNotFound
        );
        assert_eq!(
            post_failure(&SendError::IsArchived).refusal,
            ChannelRefusal::IsArchived
        );
        assert_eq!(
            post_failure(&SendError::from_code("ratelimited")),
            PostFailure {
                refusal: ChannelRefusal::Other,
                class: "rate_limited",
                detail: "slack chat.postMessage not ok: ratelimited".into(),
            }
        );
    }
}
