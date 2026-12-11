//! The Slack channel: what a notification says in Slack, and how its DM went.
//!
//! Who each recipient is in their org's Slack, the first-time lookup by email
//! and the post itself are the Slack domain's, behind its driver port
//! (`oxy_slack_contracts::dm::SlackDirectMessages`, which `oxy-server` hands
//! the delivery executor and the inline transport). This keeps the message:
//! its text and blocks, the same for every recipient, and what the DM's
//! outcome is in the delivery ledger.
//!
//! The DM says which app sent it: every notification comes from the same
//! Oxygen bot, and "Opening list is late" means nothing without its source.

use oxy_oltp::inbox::InboxMessage;
use oxy_slack_contracts::dm::{DmOutcome, SlackDm};
use serde_json::{Value, json};

use super::channels::ChannelOutcome;

/// Slack refuses a section whose text is longer than this.
const SECTION_LIMIT: usize = 3000;
/// …and a button whose URL is.
const BUTTON_URL_LIMIT: usize = 3000;

/// What one notification says in Slack, the same for every recipient.
pub struct SlackMessage<'a> {
    pub content: &'a InboxMessage,
    /// The absolute link, when the notification has one.
    pub url: Option<&'a str>,
    /// The app's name, or "Oxygen" for a platform notice.
    pub sender: &'a str,
}

/// The DM every recipient of `message` gets.
pub fn dm(message: &SlackMessage<'_>) -> SlackDm {
    SlackDm {
        text: slack_text(message),
        blocks: slack_blocks(message),
    }
}

/// The DM's outcome in the delivery ledger. Reasons are fixed codes, stored
/// as-is: a person who cannot be found is `not_linked`; a lookup or a post that
/// can be retried is `failed`, so the queue's retry runs it again.
pub fn outcome(dm: DmOutcome) -> ChannelOutcome {
    match dm {
        DmOutcome::Sent => ChannelOutcome::Sent,
        DmOutcome::NotLinked => ChannelOutcome::Skipped("not_linked"),
        DmOutcome::Failed => ChannelOutcome::Failed("provider_error"),
    }
}

/// Slack's three reserved characters, escaped as Slack documents.
fn slack_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The notification's title and body, escaped, cut to fit a section.
fn section_text(content: &InboxMessage) -> String {
    let mut text = format!("*{}*", slack_escape(&content.title));
    if let Some(body) = &content.body {
        text.push('\n');
        text.push_str(&slack_escape(body));
    }
    if text.chars().count() > SECTION_LIMIT {
        text = text.chars().take(SECTION_LIMIT - 1).collect();
        text.push('…');
    }
    text
}

/// The fallback Slack shows in a push and where blocks cannot render.
fn slack_text(message: &SlackMessage<'_>) -> String {
    let mut text = format!("*{}*", slack_escape(&message.content.title));
    if let Some(body) = &message.content.body {
        text.push('\n');
        text.push_str(&slack_escape(body));
    }
    if let Some(url) = message.url {
        // `<url|label>` has no escape for `|`.
        text.push_str(&format!("\n<{}|Open>", url.replace('|', "%7C")));
    }
    text
}

/// The message itself: what it says, who sent it, and a button to it.
fn slack_blocks(message: &SlackMessage<'_>) -> Value {
    let mut blocks = vec![
        json!({ "type": "section", "text": { "type": "mrkdwn", "text": section_text(message.content) } }),
        json!({ "type": "context", "elements": [
            { "type": "mrkdwn", "text": slack_escape(message.sender) }
        ] }),
    ];
    if let Some(url) = message.url.filter(|u| u.len() <= BUTTON_URL_LIMIT) {
        blocks.push(json!({ "type": "actions", "elements": [{
            "type": "button",
            "text": { "type": "plain_text", "text": "Open" },
            "url": url,
        }] }));
    }
    Value::Array(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn content(title: &str, body: Option<&str>) -> InboxMessage {
        InboxMessage {
            id: Uuid::nil(),
            app_id: None,
            kind: "k".into(),
            title: title.into(),
            body: body.map(str::to_string),
            link: None,
            email_subject: None,
            email_html: None,
            email_text: None,
        }
    }

    fn message<'a>(content: &'a InboxMessage, url: Option<&'a str>) -> SlackMessage<'a> {
        SlackMessage {
            content,
            url,
            sender: "Store <Ops>",
        }
    }

    #[test]
    fn slack_text_cannot_be_turned_into_a_mention_or_a_link() {
        let c = content("<!channel> & co", Some("<https://x|y>"));
        assert_eq!(
            slack_text(&message(&c, None)),
            "*&lt;!channel&gt; &amp; co*\n&lt;https://x|y&gt;"
        );
    }

    #[test]
    fn slack_text_links_once_with_a_safe_url() {
        let c = content("Done", None);
        assert_eq!(
            slack_text(&message(&c, Some("https://a.example/x|y"))),
            "*Done*\n<https://a.example/x%7Cy|Open>"
        );
    }

    #[test]
    fn the_blocks_say_who_sent_it_and_link_with_a_button() {
        let c = content("Late", Some("Clovis"));
        let blocks = slack_blocks(&message(&c, Some("https://a.example/l/1")));
        assert_eq!(
            blocks,
            json!([
                { "type": "section", "text": { "type": "mrkdwn", "text": "*Late*\nClovis" } },
                { "type": "context", "elements": [{ "type": "mrkdwn", "text": "Store &lt;Ops&gt;" }] },
                { "type": "actions", "elements": [{
                    "type": "button",
                    "text": { "type": "plain_text", "text": "Open" },
                    "url": "https://a.example/l/1",
                }] },
            ])
        );
    }

    #[test]
    fn no_link_means_no_button_and_an_overlong_url_is_dropped() {
        let c = content("Late", None);
        assert_eq!(
            slack_blocks(&message(&c, None)).as_array().unwrap().len(),
            2
        );
        let long = format!("https://a.example/{}", "x".repeat(BUTTON_URL_LIMIT));
        assert_eq!(
            slack_blocks(&message(&c, Some(&long)))
                .as_array()
                .unwrap()
                .len(),
            2,
            "Slack refuses the whole message over a too-long button URL"
        );
    }

    #[test]
    fn each_dm_outcome_keeps_its_ledger_code() {
        assert_eq!(outcome(DmOutcome::Sent), ChannelOutcome::Sent);
        assert_eq!(
            outcome(DmOutcome::NotLinked),
            ChannelOutcome::Skipped("not_linked")
        );
        assert_eq!(
            outcome(DmOutcome::Failed),
            ChannelOutcome::Failed("provider_error")
        );
    }

    #[test]
    fn a_body_that_escapes_past_slacks_limit_is_cut_to_fit() {
        // 2,000 ampersands escape to 10,000 characters.
        let c = content("T", Some(&"&".repeat(2000)));
        let text = section_text(&c);
        assert_eq!(text.chars().count(), SECTION_LIMIT);
        assert!(text.ends_with('…'));
    }
}
