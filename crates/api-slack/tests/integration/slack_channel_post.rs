//! The request Slack receives for a post through the Slack driver ports, and
//! what its refusal becomes. In-process, no database: the poster is driven
//! directly at a mock Slack.
//!
//! Out of `oxy-api-metric-monitoring`'s insights-delivery tests with the post
//! (Slack contracts PR1): Slack answers a refusal with HTTP 200 and
//! `ok: false`, and that has to come back as a refusal — a client that read the
//! status code would record it as sent and the insight would never be
//! announced.

use oxy_api_slack::delivery::ClientPoster;
use oxy_slack::poster::SlackPoster;
use oxy_slack_client::SlackClient;
use oxy_slack_contracts::channels::ChannelRefusal;
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CHANNEL: &str = "C0123ABCDEF";

#[tokio::test]
async fn slack_receives_the_post_as_the_orgs_app() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat.postMessage"))
        .and(header("authorization", "Bearer xoxb-test"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "ok": true })))
        .expect(1)
        .mount(&server)
        .await;
    let blocks =
        json!([{ "type": "section", "text": { "type": "mrkdwn", "text": "*Net sales*" } }]);

    ClientPoster(SlackClient::with_base_url(server.uri()))
        .post("xoxb-test", CHANNEL, "1 new insight in Acme", &blocks)
        .await
        .expect("posted");

    let requests = server.received_requests().await.expect("recorded requests");
    let body: Value = requests[0].body_json().expect("a JSON body");
    assert_eq!(body["channel"], CHANNEL);
    assert_eq!(body["text"], "1 new insight in Acme");
    assert_eq!(body["blocks"], blocks);
}

#[tokio::test]
async fn an_ok_false_answer_is_a_refusal_someone_can_fix() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat.postMessage"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "ok": false, "error": "not_in_channel" })),
        )
        .mount(&server)
        .await;

    let refused = ClientPoster(SlackClient::with_base_url(server.uri()))
        .post("xoxb-test", CHANNEL, "1 new insight in Acme", &json!([]))
        .await
        .expect_err("ok:false is a refusal");

    assert_eq!(refused.refusal, ChannelRefusal::NotInChannel);
    assert_eq!(
        refused.detail,
        "slack chat.postMessage not ok: not_in_channel"
    );
}
