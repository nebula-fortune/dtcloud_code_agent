//! Streamable HTTP transport: communicates with a remote MCP server via HTTP POST.

use super::{expand_env_vars, make_notification, make_request, Transport};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Mutex;
use tracing;

/// HTTP transport configuration.
#[derive(Debug, Clone)]
pub struct HttpConfig {
    pub url: String,
    pub headers: HashMap<String, String>,
    pub timeout: Option<std::time::Duration>,
}

/// Streamable HTTP transport.
pub struct HttpTransport {
    client: Client,
    url: String,
    headers: HashMap<String, String>,
    session_id: Mutex<Option<String>>,
    next_id: AtomicU64,
}

impl HttpTransport {
    /// Create a new HTTP transport.
    pub fn new(config: &HttpConfig) -> Result<Self, String> {
        let url = expand_env_vars(&config.url);
        let headers: HashMap<String, String> = config
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), expand_env_vars(v)))
            .collect();

        let mut client_builder = Client::builder();
        if let Some(timeout) = config.timeout {
            client_builder = client_builder.timeout(timeout);
        }
        let client = client_builder
            .build()
            .map_err(|e| format!("failed to build HTTP client: {e}"))?;

        Ok(Self {
            client,
            url,
            headers,
            session_id: Mutex::new(None),
            next_id: AtomicU64::new(1),
        })
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }
}

#[async_trait]
impl Transport for HttpTransport {
    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id();
        let request = make_request(id, method, params);

        let mut req = self.client.post(&self.url).json(&request);

        // Set static headers.
        for (k, v) in &self.headers {
            req = req.header(k.as_str(), v.as_str());
        }

        // Set session ID if we have one.
        let session_id = self.session_id.lock().await;
        if let Some(sid) = session_id.as_ref() {
            req = req.header("Mcp-Session-Id", sid.as_str());
        }
        drop(session_id);

        let resp = req
            .send()
            .await
            .map_err(|e| format!("HTTP request failed: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("HTTP error {status}: {text}"));
        }

        // Capture session ID from response.
        if let Some(sid) = resp.headers().get("Mcp-Session-Id") {
            if let Ok(sid_str) = sid.to_str() {
                let mut session_id = self.session_id.lock().await;
                *session_id = Some(sid_str.to_string());
            }
        }

        // Parse response body.
        let body = resp
            .text()
            .await
            .map_err(|e| format!("read body error: {e}"))?;

        let response: Value = serde_json::from_str(&body).map_err(|e| {
            format!(
                "parse error: {} (body: {})",
                e,
                body.get(..body.len().min(200)).unwrap_or(&body)
            )
        })?;

        // Check for JSON-RPC error.
        if let Some(error) = response.get("error") {
            let msg = error
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown error");
            let code = error
                .get("code")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            return Err(format!("JSON-RPC error {code}: {msg}"));
        }

        Ok(response.get("result").cloned().unwrap_or(Value::Null))
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        let notification = make_notification(method, params);

        let mut req = self.client.post(&self.url).json(&notification);

        for (k, v) in &self.headers {
            req = req.header(k.as_str(), v.as_str());
        }

        let session_id = self.session_id.lock().await;
        if let Some(sid) = session_id.as_ref() {
            req = req.header("Mcp-Session-Id", sid.as_str());
        }
        drop(session_id);

        let resp = req
            .send()
            .await
            .map_err(|e| format!("HTTP request failed: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            return Err(format!("HTTP error {status} for notification {method}"));
        }

        tracing::debug!(method, "sent JSON-RPC notification via HTTP");
        Ok(())
    }

    async fn close(&self) -> Result<(), String> {
        // No persistent connection to close for HTTP.
        let mut session_id = self.session_id.lock().await;
        *session_id = None;
        Ok(())
    }
}
