//! MCP transport trait and implementations: stdio and streamable-http.

pub mod http;
pub mod stdio;

use async_trait::async_trait;
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// A transport for MCP JSON-RPC communication.
#[async_trait]
pub trait Transport: Send + Sync {
    /// Send a JSON-RPC request and receive the response.
    async fn call(&self, method: &str, params: Value) -> Result<Value, String>;

    /// Send a JSON-RPC notification (no response expected).
    async fn notify(&self, method: &str, params: Value) -> Result<(), String>;

    /// Close the transport.
    async fn close(&self) -> Result<(), String>;
}

/// Build a JSON-RPC request object.
#[must_use]
pub fn make_request(id: u64, method: &str, params: Value) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    })
}

/// Build a JSON-RPC notification object (no id, no response).
#[must_use]
pub fn make_notification(method: &str, params: Value) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
    })
}

/// Expand `${VAR}` and `${VAR:-default}` in a string using environment variables.
#[must_use]
pub fn expand_env_vars(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '$' && chars.peek() == Some(&'{') {
            chars.next(); // consume '{'
            let mut var_spec = String::new();
            while let Some(&nc) = chars.peek() {
                if nc == '}' {
                    chars.next(); // consume '}'
                    break;
                }
                if let Some(nc) = chars.next() {
                    var_spec.push(nc);
                }
            }
            result.push_str(&resolve_var_spec(&var_spec));
        } else {
            result.push(c);
        }
    }

    result
}

fn resolve_var_spec(spec: &str) -> String {
    if let Some((var, default)) = spec.split_once(":-") {
        std::env::var(var).unwrap_or_else(|_| default.to_string())
    } else {
        std::env::var(spec).unwrap_or_default()
    }
}

/// Test-only mock transport. Holds a `Vec<(method, canned_response)>` of
/// (method, response) pairs and replays them in order on each `call()`. If
/// the queue is empty when `call()` is invoked, returns an error so tests
/// catch unexpected traffic.
///
/// Use this from `tests/` integration tests to wire `McpClient` without
/// spawning real stdio subprocesses or HTTP servers.
pub struct MockTransport {
    responses: Mutex<Vec<(String, Value)>>,
    unknown_methods: Mutex<Vec<String>>,
}

impl MockTransport {
    pub fn new() -> Self {
        Self {
            responses: Mutex::new(Vec::new()),
            unknown_methods: Mutex::new(Vec::new()),
        }
    }

    pub fn enqueue(&self, method: &str, response: Value) {
        self.responses
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((method.to_string(), response));
    }

    pub fn mark_unknown(&self, method: &str) {
        self.unknown_methods
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(method.to_string());
    }

    pub fn pending(&self) -> usize {
        self.responses
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }
}

impl Default for MockTransport {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Transport for MockTransport {
    async fn call(&self, method: &str, _params: Value) -> Result<Value, String> {
        if self
            .unknown_methods
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|m| m == method)
        {
            return Err(format!("method not found: {method}"));
        }
        let mut queue = self.responses.lock().unwrap_or_else(|e| e.into_inner());
        let idx = queue
            .iter()
            .position(|(m, _)| m == method)
            .ok_or_else(|| format!("no mock response queued for method: {method}"))?;
        let (_, value) = queue.remove(idx);
        Ok(value)
    }

    async fn notify(&self, _method: &str, _params: Value) -> Result<(), String> {
        Ok(())
    }

    async fn close(&self) -> Result<(), String> {
        Ok(())
    }
}

/// Convenience: wrap `MockTransport` in an `Arc` for `McpClient::new`.
#[must_use]
pub fn mock_transport() -> Arc<MockTransport> {
    Arc::new(MockTransport::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_make_request_has_id() {
        let req = make_request(42, "test_method", serde_json::json!({"key": "val"}));
        assert_eq!(req["jsonrpc"], "2.0");
        assert_eq!(req["id"], 42);
        assert_eq!(req["method"], "test_method");
        assert_eq!(req["params"]["key"], "val");
    }

    #[test]
    fn test_make_notification_has_no_id() {
        let notif = make_notification("test_notify", serde_json::json!({"x": 1}));
        assert_eq!(notif["jsonrpc"], "2.0");
        assert!(notif.get("id").is_none());
        assert_eq!(notif["method"], "test_notify");
    }

    #[test]
    fn test_expand_env_vars() {
        std::env::set_var("TEST_MCP_KEY", "secret123");
        assert_eq!(expand_env_vars("key=${TEST_MCP_KEY}"), "key=secret123");
        assert_eq!(
            expand_env_vars("key=${TEST_MCP_KEY:-fallback}"),
            "key=secret123"
        );
        assert_eq!(
            expand_env_vars("key=${NONEXISTENT_VAR:-fallback}"),
            "key=fallback"
        );
        assert_eq!(expand_env_vars("no vars here"), "no vars here");
        std::env::remove_var("TEST_MCP_KEY");
    }
}
