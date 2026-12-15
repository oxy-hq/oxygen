use std::time::Duration;

use crate::LlmError;

/// Root of the Anthropic API — the `/messages` path is appended by
/// `AnthropicProvider::messages_url`, mirroring [`OPENAI_BASE_URL`].
///
/// Deliberately named `…_BASE_URL`, not `ANTHROPIC_API_URL`: a same-named
/// constant (`ANTHROPIC_API_URL`, a bare root) lives in `oxy-llm`, and while
/// this one held a full `/v1/messages` URL and that one held a root, the two
/// were trivially confusable — which is how a config-supplied root once reached
/// a provider that POSTed it verbatim.
pub(super) const ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com/v1";
pub(super) const ANTHROPIC_VERSION: &str = "2023-06-01";
/// Beta feature flag required for extended thinking / streaming thinking.
/// Without this header, the API silently ignores the `thinking` body
/// parameter and no thinking blocks appear in the SSE stream.
pub(super) const ANTHROPIC_THINKING_BETA: &str = "interleaved-thinking-2025-05-14";
pub(super) const OPENAI_BASE_URL: &str = "https://api.openai.com/v1";

/// The default model: in agentic-core since domain R7, kept at this path.
pub use agentic_core::llm::DEFAULT_MODEL;

pub(super) const DEFAULT_MAX_TOKENS: u32 = 4096;
/// Higher token cap used when extended thinking is enabled.  Thinking
/// output (especially Manual budgets) can consume thousands of tokens;
/// the text response needs room on top of that.
pub(super) const THINKING_MAX_TOKENS: u32 = 16384;

/// Connect timeout for LLM provider HTTP clients.  Bounds only TCP/TLS
/// connection establishment — **not** the (potentially long) streaming body.
pub(super) const LLM_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Idle read timeout for streaming LLM responses.  reqwest resets this on every
/// chunk read, so it bounds the gap *between* bytes rather than the total
/// stream duration: a legitimately long generation is fine as long as tokens
/// keep arriving, while a silently dead connection is cut instead of hanging
/// forever.  A hard overall `.timeout()` is deliberately avoided because it
/// would truncate long legitimate streams.
pub(super) const LLM_READ_TIMEOUT: Duration = Duration::from_secs(120);

/// Build a reqwest client for LLM providers with connect + idle-read timeouts.
///
/// Falls back to a default (timeout-less) client if the builder fails, which is
/// unreachable in practice for these settings — the fallback only exists so the
/// infallible `Provider::new` constructors keep their signatures.
pub(super) fn build_llm_http_client() -> reqwest::Client {
    oxy_http::builder(oxy_http::Deadline::BetweenReads(LLM_READ_TIMEOUT))
        .connect_timeout(LLM_CONNECT_TIMEOUT)
        .build()
        .unwrap_or_else(|err| {
            tracing::warn!(
                error = %err,
                "failed to build LLM HTTP client with timeouts; using default client"
            );
            oxy_http::client()
        })
}

/// Parse a `Retry-After` response header into a [`Duration`].
///
/// Only the delta-seconds form (`Retry-After: 30`) is honored — the HTTP-date
/// form is rare for 429s and, when absent or unparseable, the caller falls back
/// to its computed exponential backoff, so returning `None` is always safe.
pub(super) fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let raw = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    let secs: u64 = raw.trim().parse().ok()?;
    Some(Duration::from_secs(secs))
}

/// Send a provider request to `url` through its host's circuit breaker
/// (`oxy_http::SendGuarded`), with a failure classified by
/// [`send_error_to_llm`]. Every provider sends this way.
///
/// A built-in provider's API counts against the platform's budget of
/// breakers. Any other endpoint (a base URL from a customer's config, an
/// OpenAI-compatible server) counts against the budget of hosts customers
/// configured, so many dead endpoints cannot crowd the built-in providers'
/// breakers out.
pub(super) async fn send(
    req: reqwest::RequestBuilder,
    url: &str,
) -> Result<reqwest::Response, LlmError> {
    use oxy_http::SendGuarded;
    let sent = if is_built_in(url) {
        req.send_guarded().await
    } else {
        req.send_guarded_configured().await
    };
    sent.map_err(send_error_to_llm)
}

/// Whether `url` is under a built-in provider's API root.
fn is_built_in(url: &str) -> bool {
    [ANTHROPIC_BASE_URL, OPENAI_BASE_URL].iter().any(|base| {
        url.strip_prefix(base)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// Classify a failed `.send_guarded()` into an [`LlmError`].
///
/// Connection failures and timeouts are transient — worth a bounded retry —
/// and map to [`LlmError::Transient`]. A refusal by the provider's open
/// circuit breaker is not: a retry inside the open window is refused again, so
/// the run fails at once with the breaker's message ([`LlmError::Http`]).
/// Everything else surfaces as [`LlmError::Http`] (non-retryable).
pub(super) fn send_error_to_llm(err: oxy_http::SendError) -> LlmError {
    if err.is_connect() || err.is_timeout() {
        LlmError::Transient(err.to_string())
    } else {
        LlmError::Http(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers_with_retry_after(value: &str) -> reqwest::header::HeaderMap {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert(
            reqwest::header::RETRY_AFTER,
            reqwest::header::HeaderValue::from_str(value).unwrap(),
        );
        h
    }

    #[test]
    fn parses_delta_seconds() {
        let h = headers_with_retry_after("30");
        assert_eq!(parse_retry_after(&h), Some(Duration::from_secs(30)));
    }

    #[test]
    fn ignores_http_date_form() {
        // The rare HTTP-date form is not honored — falls back to computed backoff.
        let h = headers_with_retry_after("Wed, 21 Oct 2026 07:28:00 GMT");
        assert_eq!(parse_retry_after(&h), None);
    }

    #[test]
    fn an_open_breaker_is_not_retried() {
        let err = oxy_http::SendError::Open {
            host: "api.anthropic.com:443".into(),
            retry_after: Duration::from_secs(12),
        };
        match send_error_to_llm(err) {
            LlmError::Http(msg) => assert!(msg.contains("circuit breaker"), "{msg}"),
            other => panic!("expected a non-retryable error, got {other:?}"),
        }
    }

    #[test]
    fn only_a_built_in_api_root_counts_as_the_platform_s() {
        assert!(is_built_in("https://api.anthropic.com/v1/messages"));
        assert!(is_built_in("https://api.openai.com/v1/responses"));
        for configured in [
            "http://localhost:11434/v1/chat/completions",
            "https://gw.example/v1/responses",
            "https://api.openai.com/v1.evil.example/responses",
            "https://api.openai.com/v1@evil.example/responses",
            "https://res.openai.azure.com/openai/deployments/d/chat/completions",
        ] {
            assert!(!is_built_in(configured), "{configured}");
        }
    }

    #[test]
    fn none_when_header_absent() {
        let h = reqwest::header::HeaderMap::new();
        assert_eq!(parse_retry_after(&h), None);
    }
}
