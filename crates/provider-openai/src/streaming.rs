//! SSE streaming parser for OpenAI-compatible endpoints.

use dtcloud_code_core::message::ToolCall;
use dtcloud_code_core::provider::Chunk;
use dtcloud_code_core::error::{CoreError, Result};
use reqwest::Response;
use serde::Deserialize;
use std::collections::HashMap;
use tokio::sync::mpsc;

/// Parse an SSE response stream and send chunks to a channel.
pub fn stream_sse(
    resp: Response,
) -> Result<mpsc::Receiver<Result<Chunk>>> {
    let (tx, rx) = mpsc::channel(64);

    tokio::spawn(async move {
        if let Err(e) = process_sse_stream(resp, &tx).await {
            let _ = tx.send(Err(e)).await;
        }
    });

    Ok(rx)
}

async fn process_sse_stream(
    resp: Response,
    tx: &mpsc::Sender<Result<Chunk>>,
) -> Result<()> {
    use futures::StreamExt;

    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();

    // Accumulate partial tool calls by index.
    let mut tool_call_accum: HashMap<u32, PartialToolCall> = HashMap::new();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| CoreError::ProviderError(format!("stream error: {}", e)))?;
        buffer.push_str(&String::from_utf8_lossy(&bytes));

        // Process complete SSE lines.
        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim().to_string();
            buffer = buffer[pos + 1..].to_string();

            if line.is_empty() || line.starts_with(':') {
                continue;
            }

            if let Some(data) = line.strip_prefix("data: ") {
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
}
