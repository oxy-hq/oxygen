//! The one way to post a message to Slack.
//!
//! Every caller that puts a message in a channel or a DM goes through
//! [`SlackClient::send`] (or [`SlackClient::send_within`]): the HTTP call, the
//! rate-limit retry, the classification of Slack's refusals and the log line a
//! failed post leaves are here once. What a message says, who it goes to and
//! what a failure means for the caller's own work stay with the caller.
//!
//! A DM is a post whose `channel` is the Slack user id; `chat.postMessage`
//! opens the conversation itself, so there is no separate `conversations.open`.

use oxy_http::SendGuarded;
use std::fmt;
use std::time::Duration;

use oxy_shared::errors::OxyError;
use serde_json::Value;

use crate::SlackClient;

const METHOD: &str = "chat.postMessage";
/// How many times a rate-limited post is sent again. Slack says how long to
/// wait; two further tries ride out one throttle window without a handler
/// waiting on a token that stays throttled.
const MAX_RATE_LIMIT_RETRIES: u32 = 2;
/// The longest a single `Retry-After` is honoured for.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(10);
/// Slack's usual `Retry-After` when the header is missing.
const DEFAULT_RETRY_WAIT: Duration = Duration::from_secs(1);

/// One message: where it goes and what it says, already built.
#[derive(Debug, Clone)]
pub struct SlackPost<'a> {
    /// A channel id, or a Slack user id to DM that person as the bot.
    pub channel: &'a str,
    /// The text, and the fallback shown in a push or where blocks do not render.
    pub text: &'a str,
    pub blocks: Option<Value>,
    pub thread_ts: Option<&'a str>,
}

impl<'a> SlackPost<'a> {
    pub fn new(channel: &'a str, text: &'a str) -> Self {
        Self {
            channel,
            text,
            blocks: None,
            thread_ts: None,
        }
    }

    pub fn with_blocks(mut self, blocks: Value) -> Self {
        self.blocks = Some(blocks);
        self
    }

    pub fn in_thread(mut self, thread_ts: &'a str) -> Self {
        self.thread_ts = Some(thread_ts);
        self
    }

    fn body(&self) -> Value {
        let mut body = serde_json::json!({ "channel": self.channel, "text": self.text });
        if let Some(ts) = self.thread_ts {
            body["thread_ts"] = Value::String(ts.to_string());
        }
        if let Some(blocks) = &self.blocks {
            body["blocks"] = blocks.clone();
        }
        body
    }
}

/// A post Slack accepted.
#[derive(Debug, Clone)]
pub struct Sent {
    /// The message's timestamp, its id within the channel.
    pub ts: Option<String>,
    /// Slack's whole answer.
    pub response: Value,
}

/// Why a post did not land.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendError {
    /// The app is not a member of the channel (`not_in_channel`).
    NotInChannel,
    /// No such channel for this app, or a private one it is not in
    /// (`channel_not_found`).
    ChannelNotFound,
    /// The channel is archived (`is_archived`).
    IsArchived,
    /// Still throttled after the retries; `retry_after` is Slack's last word.
    RateLimited { retry_after: Option<Duration> },
    /// The token is revoked, expired or not valid: the installation needs
    /// reconnecting; no retry fixes it.
    TokenRevoked(String),
    /// Any other `ok: false`, with Slack's error code.
    Rejected(String),
    /// The request or the answer failed before Slack gave a verdict.
    Transport(String),
    /// [`SlackClient::send_within`]'s deadline passed.
    TimedOut(Duration),
}

impl SendError {
    /// Classify the `error` code of an `ok: false` answer.
    pub fn from_code(code: &str) -> Self {
        match code {
            "not_in_channel" => Self::NotInChannel,
            "channel_not_found" => Self::ChannelNotFound,
            "is_archived" => Self::IsArchived,
            "ratelimited" | "rate_limited" => Self::RateLimited { retry_after: None },
            "token_revoked" | "token_expired" | "invalid_auth" | "account_inactive"
            | "not_authed" => Self::TokenRevoked(code.to_string()),
            other => Self::Rejected(other.to_string()),
        }
    }

    /// Slack's error code, for the refusals Slack gave one for.
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::NotInChannel => Some("not_in_channel"),
            Self::ChannelNotFound => Some("channel_not_found"),
            Self::IsArchived => Some("is_archived"),
            Self::RateLimited { .. } => Some("ratelimited"),
            Self::TokenRevoked(c) | Self::Rejected(c) => Some(c),
            Self::Transport(_) | Self::TimedOut(_) => None,
        }
    }

    /// A short, stable name for logs and counters.
    pub fn class(&self) -> &'static str {
        match self {
            Self::NotInChannel => "not_in_channel",
            Self::ChannelNotFound => "channel_not_found",
            Self::IsArchived => "is_archived",
            Self::RateLimited { .. } => "rate_limited",
            Self::TokenRevoked(_) => "token_revoked",
            Self::Rejected(_) => "rejected",
            Self::Transport(_) => "transport",
            Self::TimedOut(_) => "timeout",
        }
    }

    /// Whether sending the same post again later can succeed: a throttle, a
    /// transport fault or a deadline. A refusal of the destination or the
    /// token cannot be fixed by a retry.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::RateLimited { .. } | Self::Transport(_) | Self::TimedOut(_)
        )
    }
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(m) => f.write_str(m),
            Self::TimedOut(d) => write!(f, "timed out after {d:?}"),
            other => write!(
                f,
                "slack {METHOD} not ok: {}",
                other.code().unwrap_or("unknown")
            ),
        }
    }
}

impl std::error::Error for SendError {}

impl From<SendError> for OxyError {
    fn from(e: SendError) -> Self {
        OxyError::RuntimeError(e.to_string())
    }
}

impl SlackClient {
    /// Post `post` as the bot `token`, riding out a rate limit.
    ///
    /// A throttled post is sent again after Slack's `Retry-After` (at most
    /// [`MAX_RATE_LIMIT_RETRIES`] times, each wait capped at [`MAX_RETRY_WAIT`]);
    /// every other failure is returned at once, classified. A failure is logged
    /// here, on target `oxy::slack_send`, with its [`SendError::class`].
    pub async fn send(&self, token: &str, post: &SlackPost<'_>) -> Result<Sent, SendError> {
        let body = post.body();
        let mut retries = 0;
        loop {
            match self.post_once(token, &body).await {
                Ok(sent) => return Ok(sent),
                Err(SendError::RateLimited { retry_after }) if retries < MAX_RATE_LIMIT_RETRIES => {
                    let wait = retry_after
                        .unwrap_or(DEFAULT_RETRY_WAIT)
                        .min(MAX_RETRY_WAIT);
                    retries += 1;
                    tracing::warn!(
                        target: "oxy::slack_send",
                        retries,
                        wait_ms = wait.as_millis() as u64,
                        "slack post rate limited; sending again"
                    );
                    tokio::time::sleep(wait).await;
                }
                Err(e) => {
                    tracing::warn!(
                        target: "oxy::slack_send",
                        class = e.class(),
                        retries,
                        error = %e,
                        "slack post failed"
                    );
                    return Err(e);
                }
            }
        }
    }

    /// One attempt, no retry: for a caller on a request path that must answer
    /// within a deadline of its own (Slack's 3-second acknowledgement window).
    /// A failure is classified and logged exactly as in [`send`](Self::send).
    pub async fn send_once(&self, token: &str, post: &SlackPost<'_>) -> Result<Sent, SendError> {
        self.post_once(token, &post.body()).await.inspect_err(|e| {
            tracing::warn!(
                target: "oxy::slack_send",
                class = e.class(),
                retries = 0,
                error = %e,
                "slack post failed"
            );
        })
    }

    /// [`send`](Self::send), given up on after `deadline` (retries included).
    pub async fn send_within(
        &self,
        token: &str,
        post: &SlackPost<'_>,
        deadline: Duration,
    ) -> Result<Sent, SendError> {
        match tokio::time::timeout(deadline, self.send(token, post)).await {
            Ok(result) => result,
            Err(_) => {
                let e = SendError::TimedOut(deadline);
                tracing::warn!(
                    target: "oxy::slack_send",
                    class = e.class(),
                    error = %e,
                    "slack post failed"
                );
                Err(e)
            }
        }
    }

    async fn post_once(&self, token: &str, body: &Value) -> Result<Sent, SendError> {
        let url = format!("{}/{METHOD}", self.base_url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("Content-Type", "application/json; charset=utf-8")
            .json(body)
            .send_guarded()
            .await
            .map_err(|e| SendError::Transport(format!("slack {METHOD} http: {e}")))?;
        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map(Duration::from_secs);
            return Err(SendError::RateLimited { retry_after });
        }
        let response: Value = resp
            .json()
            .await
            .map_err(|e| SendError::Transport(format!("slack {METHOD} json: {e}")))?;
        if response.get("ok").and_then(Value::as_bool) == Some(true) {
            let ts = response
                .get("ts")
                .and_then(Value::as_str)
                .map(str::to_string);
            Ok(Sent { ts, response })
        } else {
            let code = response
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            Err(SendError::from_code(code))
        }
    }

    /// `chat.postMessage` with the legacy `OxyError` result, one attempt
    /// ([`send_once`](Self::send_once)): its callers are request handlers. Prefer
    /// [`send`](Self::send), which retries a throttle and says why a post failed.
    pub async fn chat_post_message_with_blocks(
        &self,
        bot_token: &str,
        channel: &str,
        text: &str,
        thread_ts: Option<&str>,
        blocks: Option<Value>,
    ) -> Result<Value, OxyError> {
        let post = SlackPost {
            channel,
            text,
            blocks,
            thread_ts,
        };
        Ok(self.send_once(bot_token, &post).await?.response)
    }

    /// [`chat_post_message_with_blocks`](Self::chat_post_message_with_blocks)
    /// without blocks.
    pub async fn chat_post_message(
        &self,
        bot_token: &str,
        channel: &str,
        text: &str,
        thread_ts: Option<&str>,
    ) -> Result<Value, OxyError> {
        self.chat_post_message_with_blocks(bot_token, channel, text, thread_ts, None)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn answering(response: ResponseTemplate) -> (MockServer, SlackClient) {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat.postMessage"))
            .respond_with(response)
            .mount(&server)
            .await;
        let client = SlackClient::with_base_url(server.uri());
        (server, client)
    }

    fn not_ok(code: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(serde_json::json!({ "ok": false, "error": code }))
    }

    #[tokio::test]
    async fn a_post_carries_token_channel_text_blocks_and_thread() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat.postMessage"))
            .and(header("authorization", "Bearer xoxb-t"))
            .and(body_partial_json(serde_json::json!({
                "channel": "C1", "text": "hi", "thread_ts": "1.2", "blocks": [{ "type": "divider" }],
            })))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({ "ok": true, "ts": "9.9" })),
            )
            .expect(1)
            .mount(&server)
            .await;
        let client = SlackClient::with_base_url(server.uri());
        let post = SlackPost::new("C1", "hi")
            .in_thread("1.2")
            .with_blocks(serde_json::json!([{ "type": "divider" }]));
        let sent = client.send("xoxb-t", &post).await.expect("sent");
        assert_eq!(sent.ts.as_deref(), Some("9.9"));
    }

    #[tokio::test]
    async fn each_refusal_is_classified() {
        let cases = [
            ("not_in_channel", SendError::NotInChannel),
            ("channel_not_found", SendError::ChannelNotFound),
            ("is_archived", SendError::IsArchived),
            (
                "token_revoked",
                SendError::TokenRevoked("token_revoked".into()),
            ),
            (
                "invalid_auth",
                SendError::TokenRevoked("invalid_auth".into()),
            ),
            ("msg_too_long", SendError::Rejected("msg_too_long".into())),
        ];
        for (code, want) in cases {
            let (_server, client) = answering(not_ok(code)).await;
            let got = client
                .send("xoxb-t", &SlackPost::new("C1", "hi"))
                .await
                .expect_err(code);
            assert_eq!(got, want, "{code}");
            assert_eq!(got.code(), Some(code));
            assert!(!got.is_retryable(), "{code} is not fixed by a retry");
        }
    }

    #[tokio::test]
    async fn display_keeps_the_wording_callers_matched_on() {
        assert_eq!(
            SendError::NotInChannel.to_string(),
            "slack chat.postMessage not ok: not_in_channel"
        );
        assert_eq!(
            SendError::TimedOut(Duration::from_secs(10)).to_string(),
            "timed out after 10s"
        );
    }

    #[tokio::test]
    async fn a_throttled_post_is_sent_again_after_retry_after() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat.postMessage"))
            .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "0"))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/chat.postMessage"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({ "ok": true })),
            )
            .expect(1)
            .mount(&server)
            .await;
        let client = SlackClient::with_base_url(server.uri());
        client
            .send("xoxb-t", &SlackPost::new("C1", "hi"))
            .await
            .expect("second try lands");
    }

    #[tokio::test]
    async fn send_once_and_the_legacy_wrappers_do_not_retry_a_throttle() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat.postMessage"))
            .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "0"))
            .expect(2)
            .mount(&server)
            .await;
        let client = SlackClient::with_base_url(server.uri());
        let err = client
            .send_once("xoxb-t", &SlackPost::new("C1", "hi"))
            .await
            .expect_err("throttled");
        assert!(matches!(err, SendError::RateLimited { .. }), "{err:?}");
        client
            .chat_post_message("xoxb-t", "C1", "hi", None)
            .await
            .expect_err("throttled");
    }

    #[tokio::test]
    async fn a_post_still_throttled_after_the_retries_is_rate_limited() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat.postMessage"))
            .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "0"))
            .expect(1 + u64::from(MAX_RATE_LIMIT_RETRIES))
            .mount(&server)
            .await;
        let client = SlackClient::with_base_url(server.uri());
        let err = client
            .send("xoxb-t", &SlackPost::new("C1", "hi"))
            .await
            .expect_err("gives up");
        assert_eq!(
            err,
            SendError::RateLimited {
                retry_after: Some(Duration::ZERO)
            }
        );
        assert!(err.is_retryable());
    }

    #[tokio::test]
    async fn a_refusal_is_not_retried() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat.postMessage"))
            .respond_with(not_ok("not_in_channel"))
            .expect(1)
            .mount(&server)
            .await;
        let client = SlackClient::with_base_url(server.uri());
        client
            .send("xoxb-t", &SlackPost::new("C1", "hi"))
            .await
            .expect_err("refused");
    }

    #[tokio::test]
    async fn a_body_that_is_not_json_is_a_transport_error() {
        let (_server, client) =
            answering(ResponseTemplate::new(502).set_body_string("bad gw")).await;
        let err = client
            .send("xoxb-t", &SlackPost::new("C1", "hi"))
            .await
            .expect_err("not json");
        assert!(matches!(err, SendError::Transport(_)), "{err:?}");
        assert!(err.is_retryable());
    }

    #[tokio::test]
    async fn a_slow_slack_times_out_within_the_deadline() {
        let (_server, client) =
            answering(ResponseTemplate::new(200).set_delay(Duration::from_secs(5))).await;
        let err = client
            .send_within(
                "xoxb-t",
                &SlackPost::new("C1", "hi"),
                Duration::from_millis(50),
            )
            .await
            .expect_err("deadline");
        assert_eq!(err, SendError::TimedOut(Duration::from_millis(50)));
    }
}
