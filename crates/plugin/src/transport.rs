//! MCP transport trait: stdio and HTTP implementations.

use serde_json::Value;
use std::result::Result;

/// A transport for MCP JSON-RPC communication.
#[async_trait::async_trait]
pub trait Transport: Send + Sync {
    /// Send a JSON-RPC request and receive the response.
    async fn call(&self, method: &str, params: Value) -> Result<Value, String>;

    /// Send a JSON-RPC notification (no response expected).
    async fn notify(&self, method: &str, params: Value) -> Result<(), String>;

    /// Close the transport.
    async fn close(&self) -> Result<(), String>;
}

/// Stdio transport: communicates with a subprocess over stdin/stdout.
pub struct StdioTransport {
    // TODO: implement in M5
}

/// HTTP transport: communicates with a remote server via Streamable HTTP.
pub struct HttpTransport {
    // TODO: implement in M5
}
