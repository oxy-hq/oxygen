//! Sending one Messages API request and folding its SSE stream into
//! [`Chunk`]s: the half of a call that does not depend on how its body was
//! built, shared by [`LlmProvider::stream`] and
//! [`LlmProvider::stream_without_tool_calls`]. Moved here unchanged from
//! `stream`.

use async_stream::stream;

use super::*;
use crate::advisor::{ServerBlock, merge_delta_usage};
use crate::sse::{ApiError, pop_sse_event, sse_data};
use crate::{AdvisorUsage, Chunk, ToolCallChunk, Usage};

impl AnthropicProvider {
    /// POSTs `body` to `/messages` and streams the response.
    pub(super) async fn send(
        &self,
        body: Value,
        thinking: &ThinkingConfig,
    ) -> Result<ChunkStream, LlmError> {
        let url = self.messages_url();
        let mut req = self
            .client
            .post(&url)
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header("content-type", "application/json");

        req = self.with_beta_header(req, thinking);
        for (name, value) in &self.headers {
            req = req.header(name, value);
        }

        let response = send(req.json(&body), &url).await?;

        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            let text = response.text().await.unwrap_or_default();
            return Err(LlmError::Auth(text));
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            // Capture the provider's `Retry-After` hint before consuming the
            // body — the run loop prefers it over blind exponential backoff.
            let retry_after = parse_retry_after(response.headers());
            let text = response.text().await.unwrap_or_default();
            return Err(LlmError::RateLimit {
                message: text,
                retry_after,
            });
        }
        // 5xx are server-side and usually transient — retry on the backoff path.
        if status.is_server_error() {
            let text = response.text().await.unwrap_or_default();
            return Err(LlmError::Transient(format!("HTTP {status}: {text}")));
        }
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            if let Ok(api_err) = serde_json::from_str::<ApiError>(&text) {
                return Err(LlmError::Http(api_err.error.message));
            }
            return Err(LlmError::Http(format!("HTTP {status}: {text}")));
        }

        let s = stream! {
            use tokio_stream::StreamExt as _;

            let mut sse_buf = String::new();
            // Current open content block
            let mut block_type: Option<String> = None;
            let mut thinking_text = String::new();
            let mut thinking_sig = String::new();
            // Tool-use accumulator
            let mut tool_id = String::new();
            let mut tool_name = String::new();
            let mut tool_args = String::new();
            let mut server = ServerBlock::default();
            let mut advisor = AdvisorUsage::default();
            // Usage
            let mut input_tokens: usize = 0;
            let mut output_tokens: usize = 0;
            let mut cache_creation_input_tokens: usize = 0;
            let mut cache_read_input_tokens: usize = 0;
            let mut stop_reason = StopReason::EndTurn;

            let mut byte_stream = response.bytes_stream();

            'outer: while let Some(bytes_result) = byte_stream.next().await {
                let bytes = match bytes_result {
                    Ok(b) => b,
                    Err(e) => {
                        // A network error mid-stream is transient — surface it
                        // as such so the caller can retry on the backoff path.
                        yield Err(LlmError::Transient(e.to_string()));
                        return;
                    }
                };
                sse_buf.push_str(&String::from_utf8_lossy(&bytes));

                loop {
                    let event_text = match pop_sse_event(&mut sse_buf) {
                        Some(e) => e,
                        None => break,
                    };

                    let data = match sse_data(&event_text) {
                        Some(d) if !d.is_empty() => d,
                        _ => continue,
                    };

                    if data == "[DONE]" {
                        break 'outer;
                    }

                    let ev: Value = match serde_json::from_str(data) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };

                    match ev["type"].as_str().unwrap_or("") {
                        "message_start" => {
                            let usage = &ev["message"]["usage"];
                            input_tokens = usage["input_tokens"].as_u64().unwrap_or(0) as usize;
                            // Cache token fields are only present when prompt
                            // caching engaged on this call.  Treat absence as 0.
                            cache_creation_input_tokens = usage
                                ["cache_creation_input_tokens"]
                                .as_u64()
                                .unwrap_or(0) as usize;
                            cache_read_input_tokens = usage
                                ["cache_read_input_tokens"]
                                .as_u64()
                                .unwrap_or(0) as usize;
                        }

                        "content_block_start" => {
                            let cb = &ev["content_block"];
                            let btype = cb["type"].as_str().unwrap_or("").to_string();
                            match btype.as_str() {
                                "thinking" => {
                                    thinking_text.clear();
                                    thinking_sig.clear();
                                    // Empty initial chunk signals ThinkingStart to the consumer.
                                    yield Ok(Chunk::ThinkingSummary(String::new()));
                                }
                                "text" => {
                                    // Empty initial chunk signals start of text block.
                                    yield Ok(Chunk::Text(String::new()));
                                }
                                "tool_use" => {
                                    tool_id = cb["id"].as_str().unwrap_or("").to_string();
                                    tool_name = cb["name"].as_str().unwrap_or("").to_string();
                                    tool_args.clear();
                                }
                                _ => server.open(cb),
                            }
                            block_type = Some(btype);
                        }

                        "content_block_delta" => {
                            let delta = &ev["delta"];
                            match delta["type"].as_str().unwrap_or("") {
                                "thinking_delta" => {
                                    let t = delta["thinking"]
                                        .as_str()
                                        .unwrap_or("")
                                        .to_string();
                                    thinking_text.push_str(&t);
                                    yield Ok(Chunk::ThinkingSummary(t));
                                }
                                "signature_delta" => {
                                    thinking_sig.push_str(
                                        delta["signature"].as_str().unwrap_or(""),
                                    );
                                }
                                "text_delta" => {
                                    let t =
                                        delta["text"].as_str().unwrap_or("").to_string();
                                    yield Ok(Chunk::Text(t));
                                }
                                "input_json_delta" => {
                                    let part = delta["partial_json"].as_str().unwrap_or("");
                                    server.push_input(part, &mut tool_args);
                                }
                                _ => {}
                            }
                        }

                        "content_block_stop" => {
                            match block_type.as_deref() {
                                Some("thinking") => {
                                    let mut obj = serde_json::Map::new();
                                    obj.insert("type".into(), json!("thinking"));
                                    obj.insert(
                                        "thinking".into(),
                                        json!(thinking_text.clone()),
                                    );
                                    obj.insert(
                                        "signature".into(),
                                        json!(thinking_sig.clone()),
                                    );
                                    yield Ok(Chunk::RawBlock(ContentBlock::Thinking {
                                        provider_data: Value::Object(obj),
                                    }));
                                }
                                Some("tool_use") => {
                                    let input: Value =
                                        serde_json::from_str(&tool_args)
                                            .unwrap_or_else(|_| json!({}));
                                    yield Ok(Chunk::ToolCall(ToolCallChunk {
                                        id: tool_id.clone(),
                                        name: tool_name.clone(),
                                        input,
                                        provider_data: None,
                                    }));
                                }
                                _ => {
                                    if let Some(block) = server.close() {
                                        yield Ok(Chunk::RawBlock(block));
                                    }
                                }
                            }
                            block_type = None;
                        }

                        "message_delta" => {
                            let usage = &ev["usage"];
                            output_tokens =
                                usage["output_tokens"].as_u64().unwrap_or(0) as usize;
                            merge_delta_usage(usage, &mut input_tokens, &mut advisor);
                            // Anthropic occasionally re-reports cache tokens
                            // here; take max so a later 0 doesn't clobber a
                            // value seen at message_start.
                            raise_to(usage, "cache_creation_input_tokens", &mut cache_creation_input_tokens);
                            raise_to(usage, "cache_read_input_tokens", &mut cache_read_input_tokens);
                            if let Some(sr) = ev["delta"]["stop_reason"].as_str() {
                                stop_reason = parse_stop_reason(sr);
                            }
                        }

                        "message_stop" => {
                            yield Ok(Chunk::Done(Usage {
                                input_tokens,
                                output_tokens,
                                cache_creation_input_tokens,
                                cache_read_input_tokens,
                                stop_reason,
                                advisor,
                            }));
                            break 'outer;
                        }

                        _ => {}
                    }
                }
            }
        };

        Ok(Box::pin(s))
    }
}
