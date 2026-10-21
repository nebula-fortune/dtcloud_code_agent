//! SSE streaming parser for the Anthropic Messages API.
//!
//! Anthropic emits typed events rather than OpenAI-style `choices[].delta`:
//! - `message_start` — opens the response, carries `usage.input_tokens`.
//! - `content_block_start` — opens a block at `index` (`text`, `tool_use`,
//!   or `thinking` when the request enabled the thinking budget).
//! - `content_block_delta` — incremental payload: `text_delta` (text),
//!   `input_json_delta` (partial JSON for a `tool_use`), or
//!   `thinking_delta` (partial reasoning text from a `thinking` block).
//! - `content_block_stop` — closes a block; for `tool_use` we flush the
//!   accumulated `ToolCall`.
//! - `message_delta` — carries `usage.output_tokens`.
//! - `message_stop` — end of stream.

use dtcloud_code_core::error::Result;
use dtcloud_code_core::message::ToolCall;
use dtcloud_code_core::provider::Chunk;
use dtcloud_code_core::sse::{sse_line_stream_with_idle_timeout, DEFAULT_SSE_IDLE_TIMEOUT};
// redact_secrets 已下沉到 provider_error_classify::classify_stream_error，
// 本文件不再直接调用。
use reqwest::Response;
use serde::Deserialize;
use std::collections::HashMap;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Parse an SSE response stream and send chunks to a channel.
///
/// `cancel` is plumbed through from `Provider::stream`'s second parameter.
/// When the agent's cancellation token fires (Ctrl-C, programmatic abort),
/// the spawned read loop observes the cancellation and breaks out, stopping
/// the network read instead of draining the rest of the response. Without
/// this, a user cancelling mid-stream would still wait until the server
/// closed the connection before the agent loop noticed — making Ctrl-C
/// effectively useless during long generations.
pub fn stream_sse(
    resp: Response,
    cancel: CancellationToken,
    provider_name: String,
) -> Result<mpsc::Receiver<Result<Chunk>>> {
    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(async move {
        if let Err(e) = process_sse_stream(resp, &tx, cancel, &provider_name).await {
            let _ = tx.send(Err(e)).await;
        }
    });
    Ok(rx)
}

async fn process_sse_stream(
    resp: Response,
    tx: &mpsc::Sender<Result<Chunk>>,
    cancel: CancellationToken,
    provider_name: &str,
) -> Result<()> {
    use futures::StreamExt;

    // Byte buffering + `\n` splitting + UTF-8 fallback live in core's
    // `sse_line_stream`; this loop only does Anthropic-specific event parsing.
    let mut lines = sse_line_stream_with_idle_timeout(
        resp.bytes_stream(),
        DEFAULT_SSE_IDLE_TIMEOUT,
        provider_name,
    );

    let mut blocks: HashMap<u32, BlockAccum> = HashMap::new();
    let mut input_tokens: u32 = 0;
    let mut output_tokens: u32 = 0;
    let mut cache_read_tokens: u32 = 0;

    // Race each network line against `cancel.cancelled()`. When the agent
    // loop signals cancellation (Ctrl-C, programmatic abort), we break out
    // of the read loop immediately instead of draining the rest of the
    // server's response. Pre-C5 the cancellation token was never wired
    // here, so Ctrl-C left the read task running until the server closed
    // the stream — defeating the user's abort.
    loop {
        let item = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                // Cancellation: drop any accumulated tool blocks without
                // flushing (their JSON would be partial) and exit. The
                // task ends and the mpsc `tx` is dropped, which causes
                // `rx.recv()` in the agent loop to return `None` and
                // bubble up `Cancelled` from the run loop.
                tracing::warn!("claude SSE stream cancelled by agent");
                return Ok(());
            }
            item = lines.next() => item,
        };
        let Some(item) = item else { break };
        let line = match item {
            Ok(line) => line,
            Err(e) => return Err(e),
        };
        // Blank lines, comments, and `event:` lines carry no payload.
        if line.is_empty() || line.starts_with(':') || line.starts_with("event:") {
            continue;
        }

        let data = line
            .strip_prefix("data: ")
            .or_else(|| line.strip_prefix("data:"));
        let Some(data) = data else { continue };

        let Ok(ev) = serde_json::from_str::<AnthropicEvent>(data) else {
            tracing::warn!(data = %data, "skipping unparseable anthropic SSE data line");
            continue;
        };

        match ev.type_.as_str() {
            "message_start" => {
                if let Some(msg) = ev.message {
                    input_tokens = msg.usage.input_tokens;
                    cache_read_tokens = msg.usage.cache_read_input_tokens;
                }
            }
            "content_block_start" => {
                if let (Some(idx), Some(block)) = (ev.index, ev.content_block) {
                    let entry = blocks.entry(idx).or_default();
                    entry.kind = block.type_.clone();
                    if block.type_ == "tool_use" {
                        entry.tool_id = block.id.unwrap_or_default();
                        entry.tool_name = block.name.unwrap_or_default();
                    }
                }
            }
            "content_block_delta" => {
                if let (Some(idx), Some(delta)) = (ev.index, ev.delta) {
                    let entry = blocks.entry(idx).or_default();
                    match delta.type_.as_str() {
                        "text_delta" => {
                            if !delta.text.is_empty() {
                                let _ = tx.send(Ok(Chunk::TextDelta(delta.text.clone()))).await;
                            }
                            if entry.kind.is_empty() {
                                entry.kind = "text".to_string();
                            }
                        }
                        // Partial reasoning text from a `thinking` block
                        // (Anthropic's extended-thinking mechanism, gated
                        // by the `thinking: {type: "enabled", budget_tokens}`
                        // request field). Forward as `Chunk::ReasoningDelta`
                        // so callers can surface it in verbose mode.
                        "thinking_delta" => {
                            if !delta.thinking.is_empty() {
                                let _ = tx
                                    .send(Ok(Chunk::ReasoningDelta(delta.thinking.clone())))
                                    .await;
                            }
                            if entry.kind.is_empty() {
                                entry.kind = "thinking".to_string();
                            }
                        }
                        "input_json_delta" => {
                            entry.tool_input.push_str(&delta.partial_json);
                            if entry.kind.is_empty() {
                                entry.kind = "tool_use".to_string();
                            }
                        }
                        _ => {}
                    }
                }
            }
            "content_block_stop" => {
                if let Some(idx) = ev.index {
                    if let Some(entry) = blocks.remove(&idx) {
                        if entry.kind == "tool_use" && !entry.tool_name.is_empty() {
                            let args = if entry.tool_input.trim().is_empty() {
                                "{}".to_string()
                            } else {
                                entry.tool_input
                            };
                            let _ = tx
                                .send(Ok(Chunk::ToolCall(ToolCall {
                                    id: entry.tool_id,
                                    name: entry.tool_name,
                                    arguments: args,
                                })))
                                .await;
                        }
                    }
                }
            }
            "message_delta" => {
                // Truncation signal: `stop_reason == "max_tokens"` means the
                // generation hit the max_tokens ceiling and the output was
                // cut. Emit the marker before usage so the agent loop can
                // nudge the model to continue.
                if let Some(delta) = &ev.delta {
                    if delta.stop_reason.as_deref() == Some("max_tokens") {
                        let _ = tx.send(Ok(Chunk::OutputTruncated)).await;
                    }
                }
                if let Some(usage) = ev.usage {
                    output_tokens = usage.output_tokens;
                }
            }
            "message_stop" => {
                let _ = tx
                    .send(Ok(Chunk::Usage {
                        prompt_tokens: input_tokens,
                        completion_tokens: output_tokens,
                        cached_tokens: cache_read_tokens,
                    }))
                    .await;
                return Ok(());
            }
            "error" => {
                // Anthropic emits `error` events mid-stream for rate
                // limits / overload / server errors. Surface them to the
                // caller and stop instead of silently dropping them.
                // Stream-side errors may also leak key-shaped strings;
                // 结构化错误：流式 error 事件走共享分类（classify_stream_error
                // 内部完成脱敏），产出带 ProviderErrorKind 的 typed error，
                // 供降级链区分 rate_limit / overloaded / server_error。
                let msg = match &ev.error {
                    Some(e) if !e.message.is_empty() => format!("{}: {}", e.type_, e.message),
                    Some(e) => e.type_.clone(),
                    None => "unknown error".to_string(),
                };
                let _ = tx
                    .send(Err(
                        dtcloud_code_core::provider_error_classify::classify_stream_error(
                            ev.error.as_ref().map(|e| e.type_.as_str()).unwrap_or(""),
                            &msg,
                            provider_name,
                        ),
                    ))
                    .await;
                return Ok(());
            }
            _ => {}
        }
    }

    // Stream ended without `message_stop` (connection drop). Flush any
    // tool_use blocks still accumulated in `blocks` so partial tool calls
    // aren't silently lost (mirrors OpenAI's stream-end drain), then emit
    // best-effort usage so callers still get token accounting.
    for (_, entry) in blocks.drain() {
        if entry.kind == "tool_use" && !entry.tool_name.is_empty() {
            let args = if entry.tool_input.trim().is_empty() {
                "{}".to_string()
            } else {
                entry.tool_input
            };
            let _ = tx
                .send(Ok(Chunk::ToolCall(ToolCall {
                    id: entry.tool_id,
                    name: entry.tool_name,
                    arguments: args,
                })))
                .await;
        }
    }
    let _ = tx
        .send(Ok(Chunk::Usage {
            prompt_tokens: input_tokens,
            completion_tokens: output_tokens,
            cached_tokens: cache_read_tokens,
        }))
        .await;
    Ok(())
}

#[derive(Default)]
struct BlockAccum {
    kind: String,
    tool_id: String,
    tool_name: String,
    tool_input: String,
}

// --- SSE JSON types ---

#[derive(Debug, Deserialize)]
struct AnthropicEvent {
    #[serde(rename = "type")]
    type_: String,
    #[serde(default)]
    index: Option<u32>,
    #[serde(default)]
    content_block: Option<ContentBlock>,
    #[serde(default)]
    delta: Option<Delta>,
    #[serde(default)]
    message: Option<MessageStart>,
    #[serde(default)]
    usage: Option<DeltaUsage>,
    /// Present on `error` events (rate limits, overload, etc.).
    #[serde(default)]
    error: Option<ErrorPayload>,
}

#[derive(Debug, Deserialize)]
struct ContentBlock {
    #[serde(rename = "type")]
    type_: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Delta {
    #[serde(rename = "type")]
    #[serde(default)]
    type_: String,
    #[serde(default)]
    text: String,
    /// Partial reasoning text from a `thinking` block
    /// (`thinking_delta` event type). Present only when the request
    /// enabled thinking via `thinking: {type: "enabled", budget_tokens}`.
    #[serde(default)]
    thinking: String,
    #[serde(default)]
    partial_json: String,
    /// Present on `message_delta` events: `"end_turn"` on a normal finish,
    /// `"max_tokens"` when the generation hit the output ceiling (truncated),
    /// `"tool_use"` when the model asked for tools.
    #[serde(default)]
    stop_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MessageStart {
    #[serde(default)]
    usage: MessageStartUsage,
}

#[derive(Debug, Default, Deserialize)]
struct MessageStartUsage {
    #[serde(default)]
    input_tokens: u32,
    #[serde(default)]
    cache_read_input_tokens: u32,
}

#[derive(Debug, Deserialize)]
struct DeltaUsage {
    #[serde(default)]
    output_tokens: u32,
}

/// Payload of an Anthropic `error` stream event.
#[derive(Debug, Deserialize)]
struct ErrorPayload {
    #[serde(rename = "type")]
    type_: String,
    #[serde(default)]
    message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_delta_event() {
        let ev: AnthropicEvent = serde_json::from_str(
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi"}}"#,
        )
        .unwrap();
        assert_eq!(ev.type_, "content_block_delta");
        assert_eq!(ev.index, Some(0));
        assert_eq!(ev.delta.unwrap().text, "Hi");
    }

    #[test]
    fn parses_message_start_usage() {
        let ev: AnthropicEvent = serde_json::from_str(
            r#"{"type":"message_start","message":{"usage":{"input_tokens":42,"output_tokens":1,"cache_read_input_tokens":10}}}"#,
        )
        .unwrap();
        let usage = ev.message.unwrap().usage;
        assert_eq!(usage.input_tokens, 42);
        assert_eq!(usage.cache_read_input_tokens, 10);
    }

    #[test]
    fn parses_tool_use_block_start() {
        let ev: AnthropicEvent = serde_json::from_str(
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_abc","name":"ls"}}"#,
        )
        .unwrap();
        let block = ev.content_block.unwrap();
        assert_eq!(block.type_, "tool_use");
        assert_eq!(block.id.as_deref(), Some("toolu_abc"));
        assert_eq!(block.name.as_deref(), Some("ls"));
    }

    #[test]
    fn parses_input_json_delta() {
        let ev: AnthropicEvent = serde_json::from_str(
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"a\""}}"#,
        )
        .unwrap();
        assert_eq!(ev.delta.unwrap().partial_json, "{\"a\"");
    }

    #[test]
    fn message_start_usage_defaults_when_absent() {
        let ev: AnthropicEvent =
            serde_json::from_str(r#"{"type":"message_start","message":{}}"#).unwrap();
        let usage = ev.message.unwrap().usage;
        assert_eq!(usage.input_tokens, 0);
    }

    #[test]
    fn parses_thinking_delta_event() {
        // Anthropic emits `thinking_delta` (partial reasoning text) when
        // the request enabled the thinking budget. Must parse the `thinking`
        // field without error so the streaming loop can forward it as
        // `Chunk::ReasoningDelta`.
        let ev: AnthropicEvent = serde_json::from_str(
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"let me consider"}}"#,
        )
        .unwrap();
        let delta = ev.delta.unwrap();
        assert_eq!(delta.type_, "thinking_delta");
        assert_eq!(delta.thinking, "let me consider");
        // thinking_delta carries no `text` / `partial_json` — defaults empty.
        assert_eq!(delta.text, "");
        assert_eq!(delta.partial_json, "");
    }

    #[test]
    fn parses_thinking_block_start() {
        // A `thinking` block opens with `content_block_start` carrying
        // `type: "thinking"`. The streaming loop keys blocks by index and
        // records `kind` so the stop handler can recognise it (thinking
        // blocks flush no ToolCall).
        let ev: AnthropicEvent = serde_json::from_str(
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}"#,
        )
        .unwrap();
        let block = ev.content_block.unwrap();
        assert_eq!(block.type_, "thinking");
        assert_eq!(block.id, None);
        assert_eq!(block.name, None);
    }

    #[test]
    fn delta_thinking_defaults_when_absent() {
        // Non-thinking events must not trip the `thinking` field — serde
        // default keeps it empty so the streaming loop's `!delta.thinking.is_empty()`
        // guard skips emit cleanly.
        let ev: AnthropicEvent = serde_json::from_str(
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi"}}"#,
        )
        .unwrap();
        assert_eq!(ev.delta.unwrap().thinking, "");
    }

    #[test]
    fn parses_error_event() {
        // Anthropic sends `error` events for API errors, rate limits, etc.
        let ev: AnthropicEvent = serde_json::from_str(
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"Too many requests"}}"#,
        )
        .unwrap();
        assert_eq!(ev.type_, "error");
        // error events carry no index / delta / content_block / message
        assert!(ev.index.is_none());
        assert!(ev.delta.is_none());
    }

    #[test]
    fn parses_message_delta() {
        // `message_delta` carries token usage at the end of a stream.
        let ev: AnthropicEvent = serde_json::from_str(
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":123}}"#,
        )
        .unwrap();
        assert_eq!(ev.type_, "message_delta");
        assert_eq!(ev.usage.unwrap().output_tokens, 123);
    }

    #[test]
    fn parses_message_stop() {
        // `message_stop` signals the end of the message stream.
        let ev: AnthropicEvent = serde_json::from_str(r#"{"type":"message_stop"}"#).unwrap();
        assert_eq!(ev.type_, "message_stop");
        assert!(ev.index.is_none());
    }

    #[test]
    fn parses_content_block_stop() {
        // `content_block_stop` signals the end of one content block (text or tool_use).
        let ev: AnthropicEvent =
            serde_json::from_str(r#"{"type":"content_block_stop","index":1}"#).unwrap();
        assert_eq!(ev.type_, "content_block_stop");
        assert_eq!(ev.index, Some(1));
    }

    #[test]
    fn parses_ping_event() {
        // Anthropic sends occasional `ping` heartbeats to keep the connection alive.
        let ev: AnthropicEvent = serde_json::from_str(r#"{"type":"ping"}"#).unwrap();
        assert_eq!(ev.type_, "ping");
        assert!(ev.index.is_none());
    }

    #[test]
    fn unknown_event_type_defaults_gracefully() {
        // Unknown event types must not crash the parser — they should be
        // silently ignored by the streaming loop's match arm.
        let ev: AnthropicEvent =
            serde_json::from_str(r#"{"type":"some_future_event","index":0}"#).unwrap();
        assert_eq!(ev.type_, "some_future_event");
    }

    #[test]
    fn content_block_stop_defaults_index_when_absent() {
        // The `index` field is optional; serde default should handle its absence.
        let ev: AnthropicEvent = serde_json::from_str(r#"{"type":"content_block_stop"}"#).unwrap();
        assert_eq!(ev.type_, "content_block_stop");
        assert!(ev.index.is_none());
    }

    #[test]
    fn message_delta_usage_defaults_when_absent() {
        // `usage` is optional in message_delta; serde default must handle it.
        let ev: AnthropicEvent =
            serde_json::from_str(r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#)
                .unwrap();
        assert_eq!(ev.type_, "message_delta");
        assert!(ev.usage.is_none());
    }

    #[test]
    fn tool_use_block_stop_sequence() {
        // A complete tool-use round-trip: block_start with tool_use, input_json
        // deltas, then block_stop.
        let start: AnthropicEvent = serde_json::from_str(
            r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_xyz","name":"bash"}}"#,
        ).unwrap();
        assert_eq!(start.type_, "content_block_start");
        assert_eq!(start.index, Some(2));
        let block = start.content_block.unwrap();
        assert_eq!(block.type_, "tool_use");
        assert_eq!(block.id.as_deref(), Some("toolu_xyz"));
        assert_eq!(block.name.as_deref(), Some("bash"));

        let stop: AnthropicEvent =
            serde_json::from_str(r#"{"type":"content_block_stop","index":2}"#).unwrap();
        assert_eq!(stop.type_, "content_block_stop");
        assert_eq!(stop.index, Some(2));
    }
}
