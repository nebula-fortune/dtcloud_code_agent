//! SSE streaming parser for OpenAI-compatible endpoints.

use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::message::ToolCall;
use dtcloud_code_core::provider::Chunk;
use reqwest::Response;
use serde::Deserialize;
use std::collections::HashMap;
use tokio::sync::mpsc;

/// Parse an SSE response stream and send chunks to a channel.
pub fn stream_sse(resp: Response) -> Result<mpsc::Receiver<Result<Chunk>>> {
    let (tx, rx) = mpsc::channel(64);

    tokio::spawn(async move {
        if let Err(e) = process_sse_stream(resp, &tx).await {
            let _ = tx.send(Err(e)).await;
        }
    });

    Ok(rx)
}

async fn process_sse_stream(resp: Response, tx: &mpsc::Sender<Result<Chunk>>) -> Result<()> {
    use futures::StreamExt;

    let mut stream = resp.bytes_stream();
    // Accumulate raw bytes. Decoding to UTF-8 happens only on complete SSE
    // lines (delimited by `\n`), so a multi-byte character split across two
    // network chunks is never lossy-decoded into U+FFFD. Previously the code
    // did `String::from_utf8_lossy(&bytes)` per chunk AND rebuilt the buffer
    // with `buffer[pos+1..].to_string()` per line (O(n²)); both are fixed by
    // keeping bytes and using `drain`.
    let mut buf: Vec<u8> = Vec::with_capacity(4096);

    // Accumulate partial tool calls by index.
    let mut tool_call_accum: HashMap<u32, PartialToolCall> = HashMap::new();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| CoreError::ProviderError(format!("stream error: {e}")))?;
        buf.extend_from_slice(&bytes);

        // Process every complete line currently in the buffer.
        while let Some(nl) = buf.iter().position(|&b| b == b'\n') {
            // The line is bytes [0..nl]; strip a trailing CR if present.
            let line_end = if nl > 0 && buf[nl - 1] == b'\r' {
                nl - 1
            } else {
                nl
            };
            // Drain the line (including the `\n`) into an owned Vec. This
            // releases the borrow on `buf` so the drain compiles, and avoids
            // cloning the whole remaining tail (O(n²) in the old impl). The
            // line itself is small.
            let line_bytes: Vec<u8> = buf.drain(..=nl).collect();

            let line = if let Ok(s) = std::str::from_utf8(&line_bytes[..line_end]) {
                s
            } else {
                // A line that isn't valid UTF-8 shouldn't happen for SSE;
                // skip it rather than aborting the whole stream.
                tracing::warn!(len = line_bytes.len(), "skipping non-utf8 SSE line");
                continue;
            };
            let line = line.trim();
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
                                let _ = tx.send(Ok(Chunk::TextDelta(delta.clone()))).await;
                            }
                        }

                        // Tool call deltas — accumulate by index.
                        if let Some(tool_calls) = &choice.delta.tool_calls {
                            for tc_delta in tool_calls {
                                let idx = tc_delta.index;
                                let entry = tool_call_accum.entry(idx).or_default();

                                if let Some(id) = &tc_delta.id {
                                    entry.id = id.clone();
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
    arguments: Option<String>,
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
