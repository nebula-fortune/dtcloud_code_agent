//! Integration tests for the MCP plugin layer.
//!
//! These exercise the public `McpClient` + `McpToolAdapter` API end-to-end
//! against a `MockTransport` that doesn't require a real stdio subprocess
//! or HTTP server. The `MockTransport` is the public helper in
//! `transport::mod` — designed to be reused across plugin test files.

use dtcloud_code_core::tool::Tool;
use dtcloud_code_plugin::client::McpClient;
use dtcloud_code_plugin::tool_adapter::McpToolAdapter;
use dtcloud_code_plugin::transport::{mock_transport, MockTransport, Transport};
use serde_json::json;
use std::io::{BufRead, Write};
use std::sync::Arc;

fn build_initialized_client(server_name: &str) -> (McpClient, Arc<MockTransport>) {
    let mock = mock_transport();
    // `McpClient::initialize` calls `transport.call("initialize", _)` and then
    // `transport.notify("notifications/initialized", _)`. Queue a response for
    // the call; notify is a no-op on MockTransport.
    mock.enqueue(
        "initialize",
        json!({
            "protocolVersion": "2024-11-05",
            "serverInfo": {"name": server_name, "version": "0.0.1"},
        }),
    );
    let client = McpClient::new(server_name, mock.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async { client.initialize().await.unwrap() });
    (client, mock)
}

#[test]
fn mock_transport_replays_queued_responses_in_order() {
    let mock = MockTransport::new();
    mock.enqueue("foo", json!({"v": 1}));
    mock.enqueue("bar", json!({"v": 2}));

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let a: serde_json::Value = mock.call("foo", json!({})).await.unwrap();
        let b: serde_json::Value = mock.call("bar", json!({})).await.unwrap();
        assert_eq!(a, json!({"v": 1}));
        assert_eq!(b, json!({"v": 2}));
        assert_eq!(mock.pending(), 0, "all responses consumed");
    });
}

#[test]
fn mock_transport_returns_error_for_unqueued_method() {
    let mock = MockTransport::new();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let result: Result<serde_json::Value, String> = mock.call("missing", json!({})).await;
        let err = result.expect_err("expected error for unqueued method");
        assert!(err.contains("no mock response queued"), "got: {err}");
    });
}

#[test]
fn mock_transport_marked_unknown_returns_error() {
    let mock = MockTransport::new();
    mock.enqueue("ok", json!({}));
    mock.mark_unknown("forbidden");
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        assert!(mock.call("ok", json!({})).await.is_ok());
        let err = mock.call("forbidden", json!({})).await.unwrap_err();
        assert!(err.contains("method not found"), "got: {err}");
    });
}

#[test]
fn tool_adapter_namespaces_server_and_tool_names() {
    // The full_name field follows the mcp__<server>__<tool> convention with
    // spaces in the server name replaced by underscores.
    let mock = mock_transport();
    let client = Arc::new(McpClient::new("my server", mock));
    let adapter = McpToolAdapter::new(
        "my server",
        "list_things",
        "List things",
        json!({"type": "object"}),
        true,
        client,
    );
    assert_eq!(adapter.name(), "mcp__my_server__list_things");
    assert_eq!(adapter.description(), "List things");
    assert_eq!(adapter.schema(), json!({"type": "object"}));
    assert!(adapter.read_only());
}

#[test]
fn tool_adapter_handles_special_chars_in_server_name() {
    // Server names with spaces get normalized to `_`. Other special chars
    // (hyphens, dots) are NOT transformed — document the current behavior
    // so we don't accidentally tighten the rule.
    let mock = mock_transport();
    let client = Arc::new(McpClient::new("server name with space", mock));
    let adapter = McpToolAdapter::new(
        "server name with space",
        "tool",
        "desc",
        json!({}),
        false,
        client,
    );
    assert_eq!(adapter.name(), "mcp__server_name_with_space__tool");
    assert!(!adapter.read_only());
}

#[test]
fn tool_adapter_execute_delegates_to_client_call_tool() {
    // End-to-end: McpToolAdapter::execute must call client.call_tool with
    // a `tools/call` request and return the content text from the response.
    let (client, mock) = build_initialized_client("test_server");
    let client_arc = Arc::new(client);
    let adapter = McpToolAdapter::new(
        "test_server",
        "search",
        "Search the web",
        json!({}),
        false,
        client_arc,
    );

    // Queue the call_tool response.
    mock.enqueue(
        "tools/call",
        json!({
            "content": [{"type": "text", "text": "found 3 results"}],
        }),
    );

    let rt = tokio::runtime::Runtime::new().unwrap();
    let result = rt.block_on(async { adapter.execute(json!({"query": "rust"})).await });
    assert!(result.is_ok(), "got: {result:?}");
    let text = result.unwrap();
    assert!(text.contains("found 3 results"), "got: {text}");
}

#[test]
fn tool_adapter_execute_wraps_client_errors_with_tool_name() {
    // If client.call_tool fails, the adapter must surface an error
    // mentioning the FULL namespaced tool name (so the agent log shows
    // what failed).
    let (client, _mock) = build_initialized_client("svc");
    let client_arc = Arc::new(client);
    let adapter = McpToolAdapter::new("svc", "do_thing", "", json!({}), false, client_arc);

    // The transport has no queued `tools/call` response, so call_tool
    // returns an error from the mock.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let err = rt
        .block_on(async { adapter.execute(json!({})).await })
        .expect_err("expected error when client fails");
    assert!(err.to_string().contains("mcp__svc__do_thing"), "got: {err}");
}

#[test]
fn tool_adapter_from_server_creates_one_per_tool() {
    // `from_server` queries the client for the tool list and wraps each
    // as an McpToolAdapter. Pre-queue a `tools/list` response and verify
    // the resulting Vec has the right size and names.
    let (client, mock) = build_initialized_client("server");
    let client_arc = Arc::new(client);
    mock.enqueue(
        "tools/list",
        json!({
            "tools": [
                {"name": "alpha", "description": "A", "inputSchema": {}, "annotations": {"readOnlyHint": true}},
                {"name": "beta",  "description": "B", "inputSchema": {}, "annotations": {"readOnlyHint": false}},
            ]
        }),
    );

    let rt = tokio::runtime::Runtime::new().unwrap();
    let adapters = rt
        .block_on(async { McpToolAdapter::from_server(client_arc).await })
        .unwrap();
    assert_eq!(adapters.len(), 2);
    let names: Vec<&str> = adapters.iter().map(|a| a.name()).collect();
    assert!(names.contains(&"mcp__server__alpha"), "got: {names:?}");
    assert!(names.contains(&"mcp__server__beta"), "got: {names:?}");
    // read_only_hint is mapped through.
    let alpha = adapters
        .iter()
        .find(|a| a.name() == "mcp__server__alpha")
        .unwrap();
    let beta = adapters
        .iter()
        .find(|a| a.name() == "mcp__server__beta")
        .unwrap();
    assert!(alpha.read_only());
    assert!(!beta.read_only());
}

#[test]
fn tool_adapter_from_server_propagates_list_error() {
    let (client, _mock) = build_initialized_client("server");
    let client_arc = Arc::new(client);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let err = rt
        .block_on(async { McpToolAdapter::from_server(client_arc).await })
        .err()
        .expect("expected error from list_tools failure");
    assert!(
        err.to_string().contains("MCP list_tools failed"),
        "got: {err}"
    );
}

#[tokio::test]
async fn stdio_transport_round_trips_tool_call() {
    if std::env::var_os("DTCLOUD_MCP_MOCK_SERVER").is_some() {
        return;
    }

    let executable = std::env::current_exe().unwrap();
    let config = dtcloud_code_plugin::transport::stdio::StdioConfig {
        command: executable.display().to_string(),
        args: vec![
            "--exact".to_string(),
            "stdio_mock_server".to_string(),
            "--nocapture".to_string(),
        ],
        env: [("DTCLOUD_MCP_MOCK_SERVER".to_string(), "1".to_string())]
            .into_iter()
            .collect(),
        call_timeout: std::time::Duration::from_secs(30),
        inherit_parent_env: false,
        parent_secrets: false,
    };
    let transport = dtcloud_code_plugin::transport::stdio::StdioTransport::launch(&config)
        .await
        .unwrap();
    let client = Arc::new(McpClient::new("stdio", Arc::new(transport)));

    client.initialize().await.unwrap();
    let tools = McpToolAdapter::from_server(client.clone()).await.unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name(), "mcp__stdio__echo");
    assert_eq!(
        tools[0].execute(json!({"message": "hello"})).await.unwrap(),
        "hello"
    );
    client.close().await.unwrap();
}

#[test]
fn stdio_mock_server() {
    if std::env::var_os("DTCLOUD_MCP_MOCK_SERVER").is_none() {
        return;
    }

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    // `DTCLOUD_MCP_DELAY_FOREVER=1` makes `tools/call` swallow the request
    // and never respond — used by `stdio_mcp_respects_call_timeout` to
    // verify the transport's per-call timeout fires.
    let hang_on_call = std::env::var_os("DTCLOUD_MCP_DELAY_FOREVER").is_some();
    for line in stdin.lock().lines() {
        let line = line.unwrap();
        let request: serde_json::Value = serde_json::from_str(&line).unwrap();
        let Some(id) = request.get("id").cloned() else {
            continue;
        };
        let method = request["method"].as_str().unwrap();
        if method == "tools/call" && hang_on_call {
            // Drop the request on the floor — never reply. The test asserts
            // that the client's `call_timeout` surfaces an error rather
            // than hanging the transport forever.
            continue;
        }
        let result = match method {
            "initialize" => json!({
                "protocolVersion": "2024-11-05",
                "serverInfo": {"name": "mock", "version": "1"}
            }),
            "tools/list" => json!({
                "tools": [{
                    "name": "echo",
                    "description": "Echo a message",
                    "inputSchema": {
                        "type": "object",
                        "properties": {"message": {"type": "string"}},
                        "required": ["message"]
                    }
                }]
            }),
            "tools/call" => json!({
                "content": [{
                    "type": "text",
                    "text": request["params"]["arguments"]["message"]
                }]
            }),
            method => panic!("unexpected MCP method: {method}"),
        };
        let response = json!({"jsonrpc": "2.0", "id": id, "result": result});
        writeln!(stdout, "{response}").unwrap();
        stdout.flush().unwrap();
    }
}

#[tokio::test]
async fn stdio_mcp_respects_call_timeout() {
    if std::env::var_os("DTCLOUD_MCP_MOCK_SERVER").is_some() {
        return;
    }

    // Regression: `StdioTransport::call` used to hardcode a 30s timeout,
    // so a misbehaving server (or a network proxy that swallowed requests)
    // could hang the entire tool runtime for half a minute per call. The
    // fix plumbs the per-server `call_timeout_seconds` config through
    // `StdioConfig::call_timeout`. Here we set it to 1s and point at a
    // mock server that's been told (via env var) to never reply to
    // `tools/call`. The call must return Err within ~1s + slack, not 30s.
    let executable = std::env::current_exe().unwrap();
    let config = dtcloud_code_plugin::transport::stdio::StdioConfig {
        command: executable.display().to_string(),
        args: vec![
            "--exact".to_string(),
            "stdio_mock_server".to_string(),
            "--nocapture".to_string(),
        ],
        env: [
            ("DTCLOUD_MCP_MOCK_SERVER".to_string(), "1".to_string()),
            ("DTCLOUD_MCP_DELAY_FOREVER".to_string(), "1".to_string()),
        ]
        .into_iter()
        .collect(),
        call_timeout: std::time::Duration::from_secs(1),
        inherit_parent_env: false,
        parent_secrets: false,
    };
    let transport = dtcloud_code_plugin::transport::stdio::StdioTransport::launch(&config)
        .await
        .unwrap();

    let start = std::time::Instant::now();
    let result = transport
        .call("tools/call", json!({"name": "echo", "arguments": {}}))
        .await;
    let elapsed = start.elapsed();

    let err = result.expect_err("expected timeout, got success");
    assert!(
        err.contains("timed out"),
        "expected timeout error, got: {err}"
    );
    // The previous hardcoded value was 30s; a regression would balloon
    // this back to ~30s. Anything well under that confirms our 1s was
    // honored.
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "call took {elapsed:?}, expected ~1s (1s timeout)"
    );
}
