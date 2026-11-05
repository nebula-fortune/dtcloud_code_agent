//! Integration tests for `ClaudeProvider` streaming via `wiremock`.
//!
//! Exercise the real Anthropic Messages API SSE path end-to-end against an
//! in-process mock server:
//! - Text deltas via `content_block_delta` / `text_delta`
//! - Tool-use accumulation across `input_json_delta` chunks
//! - Auth headers (`x-api-key` + `anthropic-version`)
//! - Error responses (401, 500)
//! - Usage accounting from `message_start` + `message_delta`

use std::sync::Arc;

use dtcloud_code_core::message::{Message, ToolCall};
use dtcloud_code_core::provider::{Provider, ProviderConfig, Request, ToolSchema};
use dtcloud_code_provider_claude::ClaudeProvider;
use tokio_stream::wrappers::ReceiverStream;
use tokio_stream::StreamExt as _;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn test_provider(base_url: String) -> ClaudeProvider {
    ClaudeProvider::from_config(ProviderConfig {
        name: "test".into(),
        kind: "claude".into(),
        base_url,
        model: "claude-sonnet-4-test".into(),
        api_key: "sk-ant-test".into(),
        api_key_env: String::new(),
        extra: Default::default(),
        model_alias: None,
        compat: None,
    })
    .expect("test provider construction")
}

#[tokio::test]
async fn stream_text_deltas_are_emitted() {
    let server = MockServer::start().await;

    // A minimal Anthropic SSE stream: message_start, one text block
    // (start + delta + stop), message_delta with usage, message_stop.
    let sse_body = "\
        event: message_start\n\
        data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\n\
        event: content_block_start\n\
        data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n\
        event: content_block_delta\n\
        data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello\"}}\n\n\
        event: content_block_delta\n\
        data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\" world\"}}\n\n\
        event: content_block_stop\n\
        data: {\"type\":\"content_block_stop\",\"index\":0}\n\n\
        event: message_delta\n\
        data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":3}}\n\n\
        event: message_stop\n\
        data: {\"type\":\"message_stop\"}\n\n";

    Mock::given(method("POST"))
        .and(path("/messages"))
        .and(header("x-api-key", "sk-ant-test"))
        .and(header("anthropic-version", "2023-06-01"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse_body),
        )
        .expect(1)
        .mount(&server)
        .await;

    let provider = test_provider(server.uri());
    let rx = provider
        .stream(
            Request {
                messages: Arc::new(vec![Message::user("hi")]),
                tools: Arc::new(vec![]),
                model: None,
                reasoning_effort: None,
                max_tokens: None,
            },
            CancellationToken::default(),
        )
        .await
        .unwrap();

    let mut text = String::new();
    let mut usage: Option<(u32, u32, u32)> = None;
    let mut stream = ReceiverStream::new(rx);
    while let Some(c) = stream.next().await {
        match c.unwrap() {
            dtcloud_code_core::provider::Chunk::TextDelta(s) => text.push_str(&s),
            dtcloud_code_core::provider::Chunk::Usage {
                prompt_tokens,
                completion_tokens,
                cached_tokens,
            } => {
                usage = Some((prompt_tokens, completion_tokens, cached_tokens));
            }
            _ => {}
        }
    }
    assert_eq!(text, "Hello world");
    // input_tokens from message_start (5), output_tokens from message_delta (3).
    assert_eq!(usage, Some((5, 3, 0)));
}

#[tokio::test]
async fn stream_accumulates_tool_use_across_json_deltas() {
    let server = MockServer::start().await;

    // Tool-use block: input JSON arrives split across two input_json_delta
    // events. The parser must concatenate and emit one ToolCall at
    // content_block_stop.
    let sse_body = "\
        event: message_start\n\
        data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":2}}}\n\n\
        event: content_block_start\n\
        data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_abc\",\"name\":\"read_file\"}}\n\n\
        event: content_block_delta\n\
        data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"pat\"}}\n\n\
        event: content_block_delta\n\
        data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"h\\\":\\\"x\\\"}\"}}\n\n\
        event: content_block_stop\n\
        data: {\"type\":\"content_block_stop\",\"index\":0}\n\n\
        event: message_delta\n\
        data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":7}}\n\n\
        event: message_stop\n\
        data: {\"type\":\"message_stop\"}\n\n";

    Mock::given(method("POST"))
        .and(path("/messages"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse_body),
        )
        .mount(&server)
        .await;

    let provider = test_provider(server.uri());
    let rx = provider
        .stream(
            Request {
                messages: Arc::new(vec![Message::user("read x")]),
                tools: Arc::new(vec![ToolSchema {
                    name: "read_file".into(),
                    description: String::new(),
                    parameters: serde_json::json!({}),
                }]),
                model: None,
                reasoning_effort: None,
                max_tokens: None,
            },
            CancellationToken::default(),
        )
        .await
        .unwrap();

    let mut tool_call: Option<ToolCall> = None;
    let mut stream = ReceiverStream::new(rx);
    while let Some(c) = stream.next().await {
        if let Ok(dtcloud_code_core::provider::Chunk::ToolCall(tc)) = c {
            tool_call = Some(tc);
        }
    }
    let tc = tool_call.expect("expected one accumulated tool call");
    assert_eq!(tc.id, "toolu_abc");
    assert_eq!(tc.name, "read_file");
    assert!(tc.arguments.contains("path"));
    assert!(tc.arguments.contains("x"));
}

#[tokio::test]
async fn stream_401_returns_provider_error() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/messages"))
        .respond_with(
            ResponseTemplate::new(401)
                .insert_header("content-type", "application/json")
                .set_body_string(
                    r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
                ),
        )
        .mount(&server)
        .await;

    let provider = test_provider(server.uri());
    let result = provider
        .stream(
            Request {
                messages: Arc::new(vec![Message::user("x")]),
                tools: Arc::new(vec![]),
                model: None,
                reasoning_effort: None,
                max_tokens: None,
            },
            CancellationToken::default(),
        )
        .await;
    let err = result.expect_err("expected error for 401");
    let msg = err.to_string();
    assert!(msg.contains("401"), "expected 401 in error: {msg}");
    assert!(
        msg.contains("invalid x-api-key"),
        "expected body in error: {msg}"
    );
}

#[tokio::test]
async fn stream_500_returns_provider_error() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/messages"))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal server error"))
        .mount(&server)
        .await;

    let provider = test_provider(server.uri());
    let result = provider
        .stream(
            Request {
                messages: Arc::new(vec![Message::user("x")]),
                tools: Arc::new(vec![]),
                model: None,
                reasoning_effort: None,
                max_tokens: None,
            },
            CancellationToken::default(),
        )
        .await;
    let err = result.expect_err("expected error for 500");
    assert!(err.to_string().contains("500"), "got: {err}");
}

#[tokio::test]
async fn stream_reports_cache_read_tokens_when_present() {
    // Anthropic reports prompt-cache hits as `cache_read_input_tokens` in the
    // message_start usage block. We surface it as Chunk::Usage.cached_tokens.
    let server = MockServer::start().await;

    let sse_body = "\
        event: message_start\n\
        data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":100,\"cache_read_input_tokens\":80}}}\n\n\
        event: message_delta\n\
        data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":10}}\n\n\
        event: message_stop\n\
        data: {\"type\":\"message_stop\"}\n\n";

    Mock::given(method("POST"))
        .and(path("/messages"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse_body),
        )
        .mount(&server)
        .await;

    let provider = test_provider(server.uri());
    let rx = provider
        .stream(
            Request {
                messages: Arc::new(vec![Message::user("x")]),
                tools: Arc::new(vec![]),
                model: None,
                reasoning_effort: None,
                max_tokens: None,
            },
            CancellationToken::default(),
        )
        .await
        .unwrap();

    let mut usage: Option<(u32, u32, u32)> = None;
    let mut stream = ReceiverStream::new(rx);
    while let Some(c) = stream.next().await {
        if let Ok(dtcloud_code_core::provider::Chunk::Usage {
            prompt_tokens,
            completion_tokens,
            cached_tokens,
        }) = c
        {
            usage = Some((prompt_tokens, completion_tokens, cached_tokens));
        }
    }
    assert_eq!(usage, Some((100, 10, 80)));
}

/// Bug C5: the agent's `CancellationToken` must reach the SSE read loop so
/// that Ctrl-C actually aborts the stream instead of leaving the read task
/// alive until the server closes the connection.
///
/// The mock server returns an SSE body with **no newlines at all** so the
/// `sse_line_stream` line-buffering never yields a complete line — the read
/// loop sits parked inside `lines.next().await` indefinitely, mimicking the
/// real-world "stream that the server is still writing to" condition that
/// pre-C5 left Ctrl-C useless. Cancelling the token fires the
/// `tokio::select!` cancel arm and breaks the loop within 500ms.
///
/// Pre-C5 the cancel token wasn't wired into the stream task at all, so
/// the stream would hang forever and the `tokio::time::timeout` below
/// would fire instead of `rx.recv()` returning `None`.
#[tokio::test]
async fn stream_aborts_when_cancel_token_fires() {
    let server = MockServer::start().await;

    // SSE body with NO newlines — the line-buffer accumulates bytes but
    // never emits a complete line, so `lines.next()` is parked forever.
    let sse_body = "data: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"..."; // no \n
    Mock::given(method("POST"))
        .and(path("/messages"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse_body),
        )
        .mount(&server)
        .await;

    let provider = test_provider(server.uri());
    let cancel = CancellationToken::new();
    let rx = provider
        .stream(
            Request {
                messages: Arc::new(vec![Message::user("x")]),
                tools: Arc::new(vec![]),
                model: None,
                reasoning_effort: None,
                max_tokens: None,
            },
            cancel.clone(),
        )
        .await
        .unwrap();

    // Fire the cancel token after 50ms while the read loop is parked
    // inside `lines.next().await` (waiting for a `\n` that never comes).
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            cancel.cancel();
        }
    });

    // Drain the stream. Pre-C5 this `recv()` would hang until the wiremock
    // server is torn down; with the cancel wired through, the read task
    // exits within 500ms.
    let start = std::time::Instant::now();
    let mut stream = ReceiverStream::new(rx);
    while let Some(_c) = stream.next().await {}
    let elapsed = start.elapsed();
    assert!(
        elapsed < std::time::Duration::from_millis(500),
        "stream must close within 500ms after cancel; took {elapsed:?}"
    );
}

#[tokio::test]
async fn stream_stop_reason_max_tokens_emits_output_truncated() {
    // stop_reason=max_tokens 是正常完成态(达到输出上限):流上必须收到 OutputTruncated 信号,供 agent 循环决定 nudge 续跑。
    let server = MockServer::start().await;

    let sse_body = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":3}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

    Mock::given(method("POST"))
        .and(path("/messages"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse_body),
        )
        .expect(1)
        .mount(&server)
        .await;

    let provider = test_provider(server.uri());
    let rx = provider
        .stream(
            Request {
                messages: Arc::new(vec![Message::user("hi")]),
                tools: Arc::new(vec![]),
                model: None,
                reasoning_effort: None,
                max_tokens: None,
            },
            CancellationToken::default(),
        )
        .await
        .unwrap();

    let mut saw_truncated = false;
    let mut stream = ReceiverStream::new(rx);
    while let Some(c) = stream.next().await {
        if let Ok(dtcloud_code_core::provider::Chunk::OutputTruncated) = c {
            saw_truncated = true;
        }
    }
    assert!(
        saw_truncated,
        "stop_reason=max_tokens must emit Chunk::OutputTruncated"
    );
}

#[tokio::test]
async fn complete_reports_output_truncated_on_max_tokens() {
    // stop_reason=max_tokens 是正常完成态(达到输出上限):complete() 汇总必须带 output_truncated 标志。
    let server = MockServer::start().await;

    let sse_body = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":3}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

    Mock::given(method("POST"))
        .and(path("/messages"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse_body),
        )
        .expect(1)
        .mount(&server)
        .await;

    let provider = test_provider(server.uri());
    let resp = provider
        .complete(
            Request {
                messages: Arc::new(vec![Message::user("hi")]),
                tools: Arc::new(vec![]),
                model: None,
                reasoning_effort: None,
                max_tokens: None,
            },
            &CancellationToken::default(),
        )
        .await
        .unwrap();
    assert!(
        resp.output_truncated,
        "complete() must surface the truncation flag"
    );
    assert_eq!(resp.text, "Hi");
}
