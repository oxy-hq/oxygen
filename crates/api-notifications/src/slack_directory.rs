//! The adapter for `oxy_slack::directory::SlackDirectory`: the org's Slack
//! directory, asked with `users.lookupByEmail` through `oxy-slack-client`.
//!
//! It lives here, beside its one caller ([`crate::slack_dm`]), rather than in
//! `oxy-api-slack`: a surface never imports another (S3), and this crate
//! already holds the Slack client it borrows. It only translates Slack's
//! answer; who may be linked is decided in `oxy_slack::by_email`.

use async_trait::async_trait;
use oxy_shared::errors::OxyError;
use oxy_slack::directory::{DirectoryMatch, DirectoryMember, SlackDirectory};
use oxy_slack_client::{EmailLookup, SlackClient};

/// `users.lookupByEmail` on the client the delivery run already holds.
pub struct ClientDirectory<'a>(pub &'a SlackClient);

#[async_trait]
impl SlackDirectory for ClientDirectory<'_> {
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
}
