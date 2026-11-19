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
    // in-band thinking 治愈扫描器（compat.inband_thinking_heal 时启用）。
    let mut inband = InbandThinkingScanner::default();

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
                                // compat: in-band thinking 治愈——<think> 泄漏进正文通道时改道
                                // ReasoningDelta（InbandThinkingScanner，跨 chunk 标签缓冲）。
                                let (text_out, thinking_out) = if compat.inband_thinking_heal {
                                    inband.scan(&text)
                                } else {
                                    (Some(text), None)
                                };
                                if let Some(t) = text_out.filter(|s| !s.is_empty()) {
                                    let _ = tx.send(Ok(Chunk::TextDelta(t))).await;
                                }
                                if let Some(r) = thinking_out.filter(|s| !s.is_empty()) {
                                    let _ = tx.send(Ok(Chunk::ReasoningDelta(r))).await;
                                }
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

                    // Output truncation: `finish_reason == "length"` means
                    // the generation hit `max_tokens` and the response was
                    // cut mid-stream. Forward a marker so the agent loop can
                    // nudge the model to continue instead of treating the
                    // partial text as a finished answer.
                    if choice.finish_reason.as_deref() == Some("length") {
                        let _ = tx.send(Ok(Chunk::OutputTruncated)).await;
                    }
                }

                // Usage.
                if let Some(usage) = &parsed.usage {
                    let _ = tx
                        .send(Ok(Chunk::Usage {
                            prompt_tokens: usage.prompt_tokens,
                            completion_tokens: usage.completion_tokens,
                            cached_tokens: usage.cached_tokens(),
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
    /// Set on the final event of a choice: `"stop"` for a normal finish,
    /// `"length"` when the generation hit `max_tokens` (output truncated),
    /// `"tool_calls"` when the model asked for tools.
    #[serde(default)]
    finish_reason: Option<String>,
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
    /// OpenAI 标准(2024+ 自动缓存):`usage.prompt_tokens_details.cached_tokens`。
    /// 与 DeepSeek 私有字段并存时优先取 DeepSeek 显式值,缺失时回落标准字段
    /// ——此前只认私有字段,OpenAI/兼容端的缓存命中在 "X% cached" 统计里
    /// 恒为 0。
    #[serde(default)]
    prompt_tokens_details: Option<SsePromptTokensDetails>,
}

#[derive(Debug, Deserialize)]
struct SsePromptTokensDetails {
    #[serde(default)]
    cached_tokens: u32,
}

impl SseUsage {
    fn cached_tokens(&self) -> u32 {
        if self.prompt_cache_hit_tokens > 0 {
            self.prompt_cache_hit_tokens
        } else {
            self.prompt_tokens_details
                .as_ref()
                .map(|d| d.cached_tokens)
                .unwrap_or(0)
        }
    }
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

/// in-band thinking 治愈扫描器（omp ThinkingInbandScanner 的最小版）。
///
/// 状态机：正文 → 见 `<think>` 进入 thinking（后续改道 ReasoningDelta）
/// → 见 `</think>` 回正文。跨 chunk 边界：残余缓冲保存不足以判定的尾巴。
/// 只认 `<think>`/`</think>` 这对最常见标签（GLM/DeepSeek-R1/Qwen 系）；
/// `<thinking>`/```thinking 等变体后续按需加。
#[derive(Default)]
struct InbandThinkingScanner {
    in_thinking: bool,
    pending: String,
}

impl InbandThinkingScanner {
    /// 输入一个 text delta，输出 (正文, 思考)。二者都可为 None。
    fn scan(&mut self, delta: &str) -> (Option<String>, Option<String>) {
        // 快路径：无跨 chunk 残留且本 delta 不含 '<' 时，不可能出现标签
        // 或被劈开的标签前缀。流式响应的绝大多数 delta 走这里，省掉一次
        // 整串复制进缓冲与多次标签/前缀扫描。
        if self.pending.is_empty() && !delta.is_empty() && !delta.contains('<') {
            return if self.in_thinking {
                (None, Some(delta.to_string()))
            } else {
                (Some(delta.to_string()), None)
            };
        }
        const OPEN: &str = "<think>";
        const CLOSE: &str = "</think>";
        let mut buf = std::mem::take(&mut self.pending);
        buf.push_str(delta);
        let mut text_out = String::new();
        let mut think_out = String::new();
        loop {
            // 主标签决定状态切换；次标签（孤儿闭/嵌套开）剔除不切换。
            let (tag, tag_len, _primary) = if self.in_thinking {
                (CLOSE, CLOSE.len(), false)
            } else {
                (OPEN, OPEN.len(), true)
            };
            let (secondary, sec_len) = if self.in_thinking {
                (OPEN, OPEN.len())
            } else {
                (CLOSE, CLOSE.len())
            };
            // 找更早出现的主/次标签。
            let hit = match (buf.find(tag), buf.find(secondary)) {
                (Some(a), Some(b)) => Some((a.min(b), a < b)),
                (Some(a), None) => Some((a, true)),
                (None, Some(b)) => Some((b, false)),
                (None, None) => None,
            };
            match hit {
                Some((pos, is_primary)) => {
                    let (before, after) = buf.split_at(pos);
                    let consumed = if is_primary { tag_len } else { sec_len };
                    if self.in_thinking {
                        think_out.push_str(before);
                        // 主=CLOSE 切回正文；次=OPEN（嵌套开）只剔除。
                        if is_primary {
                            self.in_thinking = false;
                        }
                    } else {
                        text_out.push_str(before);
                        // 主=OPEN 进入 thinking；次=CLOSE（孤儿闭，prefill
                        // 场景）只剔除标签本身，正文照常。
                        if is_primary {
                            self.in_thinking = true;
                        }
                    }
                    buf = after[consumed..].to_string();
                }
                None => {
                    // 无完整标签：两种标签的前缀都可能劈在边界，取更长的保留。
                    let keep = longest_tag_prefix_suffix(&buf, tag)
                        .max(longest_tag_prefix_suffix(&buf, secondary));
                    let emit_len = buf.len() - keep;
                    let (emit, rest) = buf.split_at(emit_len);
                    if self.in_thinking {
                        think_out.push_str(emit);
                    } else {
                        text_out.push_str(emit);
                    }
                    self.pending = rest.to_string();
                    break;
                }
            }
        }
        (
            if text_out.is_empty() {
                None
            } else {
                Some(text_out)
            },
            if think_out.is_empty() {
                None
            } else {
                Some(think_out)
            },
        )
    }
}

/// `s` 的结尾有多少字节是 `tag` 的前缀（跨 chunk 标签劈开缓冲）。
fn longest_tag_prefix_suffix(s: &str, tag: &str) -> usize {
    let max = s.len().min(tag.len() - 1);
    for keep in (0..=max).rev() {
        if !s.is_char_boundary(s.len() - keep) {
            continue;
        }
        if tag.starts_with(&s[s.len() - keep..]) {
            return keep;
        }
    }
    0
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
    // 绝大多数 delta 不含任何特殊 token：先做无分配的预检，命中才走替换，
    // 避免每个 chunk 都跑 9 次 `replace`（每次都会克隆整串）。
    if !KNOWN.iter().any(|tok| s.contains(tok)) {
        return s.to_string();
    }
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
    fn standard_prompt_tokens_details_cached_tokens_parsed() {
        // OpenAI 标准自动缓存字段:此前只认 DeepSeek 私有字段,标准端点
        // 的缓存命中在统计里恒为 0。
        let chunk: SseChunk = serde_json::from_str(
            r#"{"usage":{"prompt_tokens":100,"completion_tokens":5,
                 "prompt_tokens_details":{"cached_tokens":60}}}"#,
        )
        .unwrap();
        let usage = chunk.usage.as_ref().unwrap();
        assert_eq!(usage.cached_tokens(), 60);

        // DeepSeek 显式字段优先;两者并存时不双算。
        let chunk: SseChunk = serde_json::from_str(
            r#"{"usage":{"prompt_tokens":100,"completion_tokens":5,
                 "prompt_cache_hit_tokens":80,
                 "prompt_tokens_details":{"cached_tokens":60}}}"#,
        )
        .unwrap();
        assert_eq!(chunk.usage.as_ref().unwrap().cached_tokens(), 80);

        // 都缺失 → 0(保持旧行为)。
        let chunk: SseChunk =
            serde_json::from_str(r#"{"usage":{"prompt_tokens":10,"completion_tokens":5}}"#)
                .unwrap();
        assert_eq!(chunk.usage.as_ref().unwrap().cached_tokens(), 0);
    }

    #[test]
    fn inband_scanner_routes_thinking_away_from_text() {
        let mut s = InbandThinkingScanner::default();
        let (t, r) = s.scan("前置<think>推理内容</think>后置");
        assert_eq!(t.as_deref(), Some("前置后置"));
        assert_eq!(r.as_deref(), Some("推理内容"));
    }

    #[test]
    fn inband_scanner_handles_split_tags_across_deltas() {
        // 标签劈在两个 delta 边界：'<thi' + 'nk>…'。
        let mut s = InbandThinkingScanner::default();
        let (t1, r1) = s.scan("正文<thi");
        assert_eq!(t1.as_deref(), Some("正文"));
        assert_eq!(r1, None);
        let (t2, r2) = s.scan("nk>推理</think>尾");
        assert_eq!(t2.as_deref(), Some("尾"));
        assert_eq!(r2.as_deref(), Some("推理"));
    }

    #[test]
    fn inband_scanner_unclosed_thinking_drains_to_reasoning() {
        // prefill 场景：没有开标签只有闭标签（thinking 从流开始就在进行）。
        // 注意：本实现默认 in_thinking=false，纯闭标签场景下 '继续推理…' 会
        // 先走正文——直到再次进入开标签。这个用例锁定当前语义（保守：
        // 未开标签的文本永远算正文），避免误吞正文。
        let mut s = InbandThinkingScanner::default();
        let (t, r) = s.scan("继续推理…</think>答案");
        // 当前语义：开标签从未出现，全段按正文处理；闭标签被剥掉。
        assert!(t.as_deref().unwrap().contains("继续推理…"));
        assert!(t.as_deref().unwrap().contains("答案"));
        assert!(!t.as_deref().unwrap().contains("</think>"));
        assert_eq!(r, None);
    }

    #[test]
    fn inband_scanner_plain_text_passthrough() {
        let mut s = InbandThinkingScanner::default();
        let (t, r) = s.scan("普通文本，无标签");
        assert_eq!(t.as_deref(), Some("普通文本，无标签"));
        assert_eq!(r, None);
        let (t2, _) = s.scan("a < b > c");
        assert_eq!(t2.as_deref(), Some("a < b > c"));
    }

    #[test]
    fn inband_scanner_fast_path_preserves_state() {
        // 进入 thinking 后，后续无 '<' 的 delta 直接改道 reasoning。
        let mut s = InbandThinkingScanner::default();
        let (t, r) = s.scan("<think>第一步");
        assert_eq!(t, None);
        assert_eq!(r.as_deref(), Some("第一步"));
        let (t2, r2) = s.scan("第二步");
        assert_eq!(t2, None);
        assert_eq!(r2.as_deref(), Some("第二步"));
        // 空 delta 保持原语义：(None, None)。
        assert_eq!(s.scan(""), (None, None));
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
        // 预检不能误伤普通尖括号文本（代码、HTML 片段很常见）。
        let angle = "if a < b && c > d { }";
        assert_eq!(strip_known_template_tokens(angle), angle);
    }
}
