//! Integration tests for `OpenAiProvider` streaming via `wiremock`.
//!
//! These exercise the real HTTP/SSE path end-to-end against an in-process mock
//! server, covering:
//! - Successful SSE streaming with text deltas
//! - Error responses (401, 500)
//! - SSE `[DONE]` sentinel + accumulated tool calls
//! - Bearer auth header presence

use std::sync::Arc;

use dtcloud_code_core::message::{Message, ToolCall};
use dtcloud_code_core::provider::{Provider, ProviderConfig, Request, ToolSchema};
use dtcloud_code_provider_openai::OpenAiProvider;
use tokio_stream::wrappers::ReceiverStream;
use tokio_stream::StreamExt as _;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn test_provider(base_url: String) -> OpenAiProvider {
    OpenAiProvider::from_config(ProviderConfig {
        name: "test".into(),
        kind: "openai".into(),
        base_url,
        model: "test-model".into(),
        api_key: "sk-test".into(),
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

    // SSE event stream: two text deltas + [DONE].
    let sse_body = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n\
                    data: {\"choices\":[{\"delta\":{\"content\":\" world\"}}]}\n\n\
                    data: [DONE]\n\n";

    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(header("authorization", "Bearer sk-test"))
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
    let mut stream = ReceiverStream::new(rx);
    while let Some(c) = stream.next().await {
        if let Ok(dtcloud_code_core::provider::Chunk::TextDelta(s)) = c {
            text.push_str(&s);
        }
    }
    assert_eq!(text, "Hello world");
}

#[tokio::test]
async fn stream_data_line_without_space_is_accepted() {
    // SSE spec: the space after `data:` is optional. Some OpenAI-compatible
    // servers omit it (`data:foo` instead of `data: foo`). The parser must
    // handle both.
    let server = MockServer::start().await;

    let sse_body = "data:{\"choices\":[{\"delta\":{\"content\":\"no-space\"}}]}\n\n\
                    data: [DONE]\n\n";

    Mock::given(method("POST"))
        .and(path("/chat/completions"))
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

    let mut text = String::new();
    let mut stream = ReceiverStream::new(rx);
    while let Some(c) = stream.next().await {
        if let Ok(dtcloud_code_core::provider::Chunk::TextDelta(s)) = c {
            text.push_str(&s);
        }
    }
    assert_eq!(
        text, "no-space",
        "data:foo (no space) must parse the same as data: foo"
    );
}

#[tokio::test]
async fn stream_sends_bearer_auth_header() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(header("authorization", "Bearer my-secret-key-123"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string("data: [DONE]\n\n"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let provider = OpenAiProvider::from_config(ProviderConfig {
        name: "test".into(),
        kind: "openai".into(),
        base_url: server.uri(),
        model: "test-model".into(),
        api_key: "my-secret-key-123".into(),
        api_key_env: String::new(),
        extra: Default::default(),
        model_alias: None,
        compat: None,
    })
    .expect("test provider construction");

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

    // Drain the stream so the request is made and validated by wiremock.
    let mut stream = ReceiverStream::new(rx);
    while let Some(c) = stream.next().await {
        let _ = c.unwrap();
    }
    // If the header matcher didn't match, wiremock fails the test.
}

#[tokio::test]
async fn stream_401_returns_provider_error() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(401)
                .insert_header("content-type", "application/json")
                .set_body_string(
                    r#"{"error":{"message":"auth fails","type":"authentication_error"}}"#,
                ),
        )
        .mount(&server)
        .await;

    let provider = test_provider(server.uri());
    // HTTP error status is checked synchronously inside `stream()` (before the
    // SSE parser task spawns), so the error comes back via Result::Err here,
    // not through the channel.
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
    assert!(msg.contains("auth fails"), "expected body in error: {msg}");
}

#[tokio::test]
async fn stream_500_returns_provider_error() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/chat/completions"))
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
async fn stream_accumulates_tool_call_deltas() {
    let server = MockServer::start().await;

    // SSE stream with split tool_call deltas across three events. The parser
    // must accumulate by index and emit a single ToolCall chunk at [DONE].
    let sse_body = "\
        data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read_\"}}]}}]}\n\n\
        data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"pat\"}}]}}]}\n\n\
        data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"h\\\":\\\"x\\\"}\"}}]}}]}\n\n\
        data: [DONE]\n\n";

    Mock::given(method("POST"))
        .and(path("/chat/completions"))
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
    assert_eq!(tc.id, "call_1");
    assert_eq!(tc.name, "read_"); // truncated name as the mock sent it
    assert!(tc.arguments.contains("path"));
}

#[tokio::test]
async fn stream_empty_done_only_closes_channel_cleanly() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string("data: [DONE]\n\n"),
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

    // [DONE] with no content/tool_calls means the parser just exits. The
    // channel may close without yielding any chunks. Drain it and confirm
    // we get to the channel-closed (None) state cleanly.
    let mut stream = ReceiverStream::new(rx);
    while let Some(c) = stream.next().await {
        assert!(c.is_ok(), "expected Ok chunk, got: {c:?}");
    }
    // Reaching here means the channel closed cleanly.
}

/// Bug C5: the agent's `CancellationToken` must reach the SSE read loop so
/// that Ctrl-C actually aborts the stream. Symmetric counterpart to the
/// Claude `messages_integration.rs` test — same fix, two providers, two
/// test files so a regression in either crate is caught.
///
/// The mock server returns an SSE body with NO newlines so the line
/// buffer never yields a complete line and `lines.next().await` parks
/// forever (mirroring the real-world "server still writing" condition).
/// Cancelling the token fires the `tokio::select!` cancel arm and exits
/// within 500ms.
#[tokio::test]
async fn stream_aborts_when_cancel_token_fires() {
    let server = MockServer::start().await;

    let sse_body = "data: {\"choices\":[{\"delta\":{\"content\":\"..."; // no \n
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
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

    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            cancel.cancel();
        }
    });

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
async fn stream_finish_reason_length_emits_output_truncated() {
    // finish_reason=length 是正常完成态(达到输出上限):流上除文本增量外
    // 必须收到 OutputTruncated 信号,供 agent 循环决定 nudge 续跑。
    let server = MockServer::start().await;

    let sse_body = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\n                    data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\n                    data: [DONE]\n\n";

    Mock::given(method("POST"))
        .and(path("/chat/completions"))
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
    let mut saw_truncated = false;
    let mut stream = ReceiverStream::new(rx);
    while let Some(c) = stream.next().await {
        match c {
            Ok(dtcloud_code_core::provider::Chunk::TextDelta(s)) => text.push_str(&s),
            Ok(dtcloud_code_core::provider::Chunk::OutputTruncated) => saw_truncated = true,
            _ => {}
        }
    }
    assert!(
        saw_truncated,
        "finish_reason=length must emit Chunk::OutputTruncated"
    );
    assert_eq!(text, "Hi");
}

#[tokio::test]
async fn complete_reports_output_truncated_on_length() {
    let server = MockServer::start().await;

    let sse_body = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\n                    data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\n                    data: [DONE]\n\n";

    Mock::given(method("POST"))
        .and(path("/chat/completions"))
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
