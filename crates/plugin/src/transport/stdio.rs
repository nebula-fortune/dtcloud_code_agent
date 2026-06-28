//! Stdio transport: communicates with a subprocess over stdin/stdout via JSON-RPC.

use super::{Transport, expand_env_vars, make_request, make_notification};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;
use tracing;

/// Stdio transport configuration.
#[derive(Debug, Clone)]
pub struct StdioConfig {
    pub command: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
}

/// Stdio transport: one JSON message per line over the child's stdin/stdout.
pub struct StdioTransport {
    child: Mutex<Option<Child>>,
    stdin: Mutex<ChildStdin>,
    stdout: Mutex<BufReader<ChildStdout>>,
    next_id: AtomicU64,
}

impl StdioTransport {
    /// Launch the subprocess and establish the transport.
    pub async fn launch(config: &StdioConfig) -> Result<Self, String> {
        let command = expand_env_vars(&config.command);
        let args: Vec<String> = config.args.iter().map(|a| expand_env_vars(a)).collect();

        let mut cmd = Command::new(&command);
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // Set environment variables (expanded).
        for (k, v) in &config.env {
            cmd.env(k, expand_env_vars(v));
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to spawn '{}': {}", command, e))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "child has no stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "child has no stdout".to_string())?;

        Ok(Self {
            child: Mutex::new(Some(child)),
            stdin: Mutex::new(stdin),
            stdout: Mutex::new(BufReader::new(stdout)),
            next_id: AtomicU64::new(1),
        })
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }
}

#[async_trait]
impl Transport for StdioTransport {
    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id();
        let request = make_request(id, method, params);
        let line = serde_json::to_string(&request)
            .map_err(|e| format!("serialize error: {}", e))?;

        // Write request.
        {
            let mut stdin = self.stdin.lock().await;
            stdin
                .write_all(line.as_bytes())
                .await
                .map_err(|e| format!("write error: {}", e))?;
            stdin
                .write_all(b"\n")
                .await
                .map_err(|e| format!("write error: {}", e))?;
            stdin
                .flush()
                .await
                .map_err(|e| format!("flush error: {}", e))?;
        }

        tracing::debug!(method, id, "sent JSON-RPC request");

        // Read response.
        let mut line = String::new();
        {
            let mut stdout = self.stdout.lock().await;
            stdout
                .read_line(&mut line)
                .await
                .map_err(|e| format!("read error: {}", e))?;
        }

        let line = line.trim();
        if line.is_empty() {
            return Err("empty response from MCP server".to_string());
        }

        let response: Value = serde_json::from_str(line)
            .map_err(|e| format!("parse error: {} (line: {})", e, line))?;

        // Check for JSON-RPC error.
        if let Some(error) = response.get("error") {
            let msg = error
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown error");
            let code = error
                .get("code")
                .and_then(|v| v.as_i64())
                .unwrap_or(-1);
            return Err(format!("JSON-RPC error {}: {}", code, msg));
        }

        // Return the result field.
        Ok(response
            .get("result")
            .cloned()
            .unwrap_or(Value::Null))
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        let notification = make_notification(method, params);
        let line = serde_json::to_string(&notification)
            .map_err(|e| format!("serialize error: {}", e))?;

        let mut stdin = self.stdin.lock().await;
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("write error: {}", e))?;
        stdin
            .write_all(b"\n")
            .await
            .map_err(|e| format!("write error: {}", e))?;
        stdin
            .flush()
            .await
            .map_err(|e| format!("flush error: {}", e))?;

        tracing::debug!(method, "sent JSON-RPC notification");
        Ok(())
    }

    async fn close(&self) -> Result<(), String> {
        let mut child = self.child.lock().await;
        if let Some(mut child) = child.take() {
            let _ = child.kill().await;
        }
        Ok(())
    }
}
