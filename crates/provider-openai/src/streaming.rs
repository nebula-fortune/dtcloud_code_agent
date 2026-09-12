//! SSE streaming parser for OpenAI-compatible endpoints.

use dtcloud_code_core::error::Result;
use dtcloud_code_core::message::ToolCall;
use dtcloud_code_core::provider::Chunk;
use dtcloud_code_core::sse::{sse_line_stream_with_idle_timeout, DEFAULT_SSE_IDLE_TIMEOUT};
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
    compat: dtcloud_code_core::provider::ModelCompat,
) -> Result<mpsc::Receiver<Result<Chunk>>> {
    let (tx, rx) = mpsc::channel(64);

    tokio::spawn(async move {
        if let Err(e) = process_sse_stream(resp, &tx, cancel, &provider_name, &compat).await {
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
    compat: &dtcloud_code_core::provider::ModelCompat,
) -> Result<()> {
    use futures::StreamExt;

    // Byte buffering + `\n` splitting + UTF-8 fallback live in core's
    // `sse_line_stream`; this loop only does OpenAI-specific `data:` parsing.
    let mut lines = sse_line_stream_with_idle_timeout(
        resp.bytes_stream(),
        DEFAULT_SSE_IDLE_TIMEOUT,
        provider_name,
    );

    // Accumulate partial tool calls by index.
    let mut tool_call_accum: HashMap<u32, PartialToolCall> = HashMap::new();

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
                // Cancellation: drop the partial tool-call accumulator
                // without flushing (the JSON would be partial) and exit.
                // The task ends and the mpsc `tx` is dropped, which makes
                // `rx.recv()` in the agent loop return `None` and the
                // run loop propagate `Cancelled`.
                tracing::warn!("openai SSE stream cancelled by agent");
                return Ok(());
            }
            item = lines.next() => item,
        };
        let Some(item) = item else { break };
        let line = match item {
            Ok(line) => line,
            Err(e) => return Err(e),
        };
        if line.is_empty() || line.starts_with(':') {
            continue;
        }

        // SSE spec: `data:` lines carry the event payload. The colon is required,
        // but the space after it is optional — both `data: foo` and `data:foo`
        // are valid per the spec. Try the space variant first (the common one
        // from OpenAI/etc), then fall back to the no-space variant.
        let data = line
            .strip_prefix("data: ")
            .or_else(|| line.strip_prefix("data:"));
        if let Some(data) = data {
            if data.trim() == "[DONE]" {
                // Flush any remaining tool calls.
                for (_, ptc) in tool_call_accum.drain() {
                    if !ptc.name.is_empty() {
                        let _ = tx
                            .send(Ok(Chunk::ToolCall(ToolCall {
                                id: ptc.id,
                                name: ptc.name,
                                arguments: ptc.arguments,
                            })))
                            .await;
                    }
                }
                return Ok(());
            }

            if let Ok(parsed) = serde_json::from_str::<SseChunk>(data) {
                if let Some(choice) = parsed.choices.first() {
                    // Text delta.
                    if let Some(delta) = &choice.delta.content {
                        if !delta.is_empty() {
                            // compat: DeepSeek 等端点在 delta.content 里泄漏
                            // chat-template 特殊 token（omp 坑清单）——剥离已知集合。
                            let text = if compat.strip_template_tokens {
                                strip_known_template_tokens(delta)
                            } else {
                                delta.clone()
                            };
                            if !text.is_empty() {
                                let _ = tx.send(Ok(Chunk::TextDelta(text))).await;
                            }
                        }
                    }

                    // Reasoning/thinking content delta — DeepSeek-R1 /
                    // GLM-zhipu / Qwen-thinking / Moonshot Kimi K2-thinking
                    // all emit this side-channel alongside `content`.
                    // Forward to the agent loop so UIs can surface it in
                    // verbose mode; discarded by `complete`.
                    if let Some(reasoning) = &choice.delta.reasoning_content {
                        if !reasoning.is_empty() {
                            let _ = tx.send(Ok(Chunk::ReasoningDelta(reasoning.clone()))).await;
                        }
                    }

                    // Tool call deltas — accumulate by index.
                    if let Some(tool_calls) = &choice.delta.tool_calls {
                        for tc_delta in tool_calls {
                            let idx = tc_delta.index;
                            let entry = tool_call_accum.entry(idx).or_default();

                            if let Some(id) = &tc_delta.id {
                                // compat: Mistral 系要求 tool id 恰好 9 位字母数字
                                //（omp 坑清单 normalizeMistralToolId）——入口统一规范，
                                // 历史回放的 id 与 tool 消息自然同形态。
                                entry.id = if compat.tool_call_id_pad9 {
                                    pad9_tool_id(id)
                                } else {
                                    id.clone()
                                };
                            }
                            if let Some(func) = &tc_delta.function {
                                if let Some(name) = &func.name {
                                    entry.name = name.clone();
                                }
                                if let Some(args) = &func.arguments {
                                    entry.arguments.push_str(args);
                                }
                            }
                        }
                    }
                }

                // Usage.
                if let Some(usage) = &parsed.usage {
                    let _ = tx
                        .send(Ok(Chunk::Usage {
                            prompt_tokens: usage.prompt_tokens,
                            completion_tokens: usage.completion_tokens,
                            cached_tokens: usage.prompt_cache_hit_tokens,
                        }))
                        .await;
                }
            }
        }
    }

    // Stream ended without a `[DONE]` sentinel (server closed the connection
    // early, network drop, etc.). Flush any tool calls accumulated so far so
    // the agent doesn't lose them — same drain as the `[DONE]` path above.
    for (_, ptc) in tool_call_accum.drain() {
        if !ptc.name.is_empty() {
            let _ = tx
                .send(Ok(Chunk::ToolCall(ToolCall {
                    id: ptc.id,
                    name: ptc.name,
                    arguments: ptc.arguments,
                })))
                .await;
        }
    }

    Ok(())
}

/// A partially accumulated tool call.
#[derive(Default)]
struct PartialToolCall {
    id: String,
    name: String,
    arguments: String,
}

// --- SSE JSON types ---

#[derive(Debug, Deserialize)]
struct SseChunk {
    // omp 坑清单：部分兼容端点在 usage-only 尾包/错误包里省略 choices，
    // serde default 让整包仍可解析，已有累积不丢。
    #[serde(default)]
    choices: Vec<SseChoice>,
    usage: Option<SseUsage>,
}

#[derive(Debug, Deserialize)]
struct SseChoice {
    delta: SseDelta,
}

#[derive(Debug, Deserialize)]
struct SseDelta {
    content: Option<String>,
    /// Reasoning/thinking content emitted by thinking models
    /// (DeepSeek-R1 / GLM-zhipu / Qwen-thinking / Moonshot Kimi
    /// K2-thinking). A side-channel separate from `content`; we
    /// forward it as `Chunk::ReasoningDelta` for callers that want
    /// to display it. Absent on plain (non-thinking) models.
    #[serde(default)]
    reasoning_content: Option<String>,
    tool_calls: Option<Vec<SseToolCallDelta>>,
}

#[derive(Debug, Deserialize)]
struct SseToolCallDelta {
    index: u32,
    id: Option<String>,
    function: Option<SseFunctionDelta>,
}

#[derive(Debug, Deserialize)]
struct SseFunctionDelta {
    name: Option<String>,
    /// 标准 OpenAI 发字符串增量；MiniMax 等兼容端点会把
    /// `function.arguments` 当 JSON 对象增量下发——非字符串感知的
    /// 中间表示两者都接住，归一成字符串后再拼接。
    #[serde(default, deserialize_with = "deserialize_args_delta")]
    arguments: Option<String>,
}

/// arguments 增量归一：字符串原样；对象/数组/其他 JSON 值序列化为
/// 紧凑 JSON 文本（对象增量按 key 覆盖的语义由上游端点保证，
/// 这里只保证不因类型漂移丢整段流）。
fn deserialize_args_delta<'de, D>(de: D) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v: Option<serde_json::Value> = Option::deserialize(de)?;
    Ok(v.map(|val| match val {
        serde_json::Value::String(s) => s,
        other => other.to_string(),
    }))
}

#[derive(Debug, Deserialize)]
struct SseUsage {
    prompt_tokens: u32,
    completion_tokens: u32,
    /// DeepSeek-specific: prompt tokens served from the KV cache.
    /// Absent on plain OpenAI; defaults to 0.
    #[serde(default)]
    prompt_cache_hit_tokens: u32,
}

/// Mistral 工具 id 规范化：截/补到恰好 9 位字母数字。
/// 超长取前 9；不足补 'A'（omp 坑清单的 pad 字符）；非字母数字替换为 'A'。
fn pad9_tool_id(id: &str) -> String {
    let mut out: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { 'A' })
        .take(9)
        .collect();
    while out.chars().count() < 9 {
        out.push('A');
    }
    out
}

/// 剥离已知 chat-template 特殊 token（omp 坑清单：DeepSeek 泄漏集合）。
/// 非贪婪全量替换；未知 token 不动（宁可泄漏不可误删正文）。
fn strip_known_template_tokens(s: &str) -> String {
    const KNOWN: &[&str] = &[
        "<|begin_of_text|>",
        "<|end_of_text|>",
        "<|begin_of_sentence|>",
        "<|end_of_sentence|>",
        "<｜begin▁of▁sentence｜>",
        "<｜end▁of▁sentence｜>",
        "<|▁begin▁of▁sentence▁|>",
        "<think>",
        "</think>",
    ];
    let mut out = s.to_string();
    for tok in KNOWN {
        out = out.replace(tok, "");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_reasoning_content_delta() {
        // DeepSeek-R1 / GLM-zhipu / Qwen-thinking emit `reasoning_content`
        // alongside `content` in the SSE delta. Must parse the field so the
        // streaming loop can forward it as `Chunk::ReasoningDelta`.
        let chunk: SseChunk = serde_json::from_str(
            r#"{"choices":[{"delta":{"content":"answer","reasoning_content":"thinking..."}}]}"#,
        )
        .unwrap();
        let delta = &chunk.choices[0].delta;
        assert_eq!(delta.content.as_deref(), Some("answer"));
        assert_eq!(delta.reasoning_content.as_deref(), Some("thinking..."));
    }

    #[test]
    fn reasoning_content_defaults_when_absent() {
        // Plain (non-thinking) models omit `reasoning_content` — serde default
        // keeps it `None` so the streaming loop's `if let Some(reasoning)` guard
        // skips emit cleanly without tripping a missing-field parse error.
        let chunk: SseChunk =
            serde_json::from_str(r#"{"choices":[{"delta":{"content":"hi"}}]}"#).unwrap();
        let delta = &chunk.choices[0].delta;
        assert_eq!(delta.reasoning_content, None);
    }

    #[test]
    fn reasoning_content_alongside_tool_calls() {
        // Thinking models can interleave reasoning with tool-call deltas in
        // the same SSE chunk; both must parse independently.
        let chunk: SseChunk = serde_json::from_str(
            r#"{"choices":[{"index":0,"delta":{"reasoning_content":"plan: call ls","tool_calls":[{"index":0,"id":"call_1","function":{"name":"ls","arguments":"{\"path\":\".\"}"}}]}}]}"#,
        )
        .unwrap();
        let delta = &chunk.choices[0].delta;
        assert_eq!(delta.reasoning_content.as_deref(), Some("plan: call ls"));
        let tc = &delta.tool_calls.as_ref().unwrap()[0];
        assert_eq!(tc.index, 0);
        assert_eq!(tc.id.as_deref(), Some("call_1"));
        assert_eq!(tc.function.as_ref().unwrap().name.as_deref(), Some("ls"));
    }

    #[test]
    fn minimax_style_object_arguments_parse_as_json_text() {
        // omp 坑清单：MiniMax 把 function.arguments 当 JSON 对象增量下发。
        // 反序列化归一为紧凑 JSON 文本，不因类型漂移丢整段流。
        let chunk: SseChunk = serde_json::from_str(
            r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"name":"ls","arguments":{"path":"."}}}]}}]}"#,
        )
        .unwrap();
        let tc = &chunk.choices[0].delta.tool_calls.as_ref().unwrap()[0];
        assert_eq!(tc.function.as_ref().unwrap().name.as_deref(), Some("ls"));
        assert_eq!(
            tc.function.as_ref().unwrap().arguments.as_deref(),
            Some("{\"path\":\".\"}")
        );
    }

    #[test]
    fn usage_only_chunk_without_choices_still_parses() {
        // (占位保持锚点唯一——真实测试在下方追加)
        // omp 坑清单：兼容端点的 usage-only 尾包省略 choices，不能炸整包。
        let chunk: SseChunk =
            serde_json::from_str(r#"{"usage":{"prompt_tokens":10,"completion_tokens":5}}"#)
                .unwrap();
        assert!(chunk.choices.is_empty());
        assert_eq!(chunk.usage.as_ref().unwrap().prompt_tokens, 10);
    }

    #[test]
    fn pad9_normalizes_tool_ids() {
        // Mistral：恰好 9 位字母数字——超长截断、不足补 A、非法字符替换。
        assert_eq!(pad9_tool_id("call_ABC123"), "callAABC1");
        assert_eq!(pad9_tool_id("short"), "shortAAAA");
        let mixed = pad9_tool_id("a-b_c/d");
        assert_eq!(mixed.len(), 9);
        assert!(mixed.chars().all(|c| c.is_ascii_alphanumeric()));
        assert!(mixed.starts_with('a'));
        assert_eq!(pad9_tool_id("123456789"), "123456789");
    }

    #[test]
    fn template_tokens_stripped_when_compat_set() {
        // DeepSeek 泄漏场景：delta.content 混入 <｜begin▁of▁sentence｜> 等 token。
        let dirty = "<|begin_of_text|>real answer";
        assert_eq!(strip_known_template_tokens(dirty), "real answer");
        let clean = "普通文本";
        assert_eq!(strip_known_template_tokens(clean), "普通文本");
    }
}
