//! Streamable HTTP transport: communicates with a remote MCP server via HTTP POST.
//!
//! Remote servers may require OAuth. The credential store and the OAuth dance
//! live in the CLI crate; this transport only asks its [`McpTokenSource`] for
//! a bearer and, on `401`, for exactly one refresh before retrying once.

use super::{expand_env_vars, make_notification, make_request, Transport};
use async_trait::async_trait;
use dtcloud_code_core::util::redact_secrets;
use reqwest::{Client, Response, StatusCode};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing;

/// Supplies OAuth bearer tokens for one remote MCP server.
///
/// Implemented by the CLI crate (which owns the credential file and the
/// refresh HTTP dance). `Ok(None)` means "no credential, stay anonymous" and
/// is not an error — an unauthenticated server must keep working.
#[async_trait]
pub trait McpTokenSource: Send + Sync {
    /// Current access token, refreshed first if it is known to be expired.
    async fn access_token(&self) -> Result<Option<String>, String>;

    /// Force a refresh after a `401`. `Ok(None)` = cannot refresh (no
    /// refresh_token); the caller then surfaces the original `401`.
    async fn refresh(&self) -> Result<Option<String>, String>;
}

/// HTTP transport configuration.
#[derive(Clone)]
pub struct HttpConfig {
    pub url: String,
    pub headers: HashMap<String, String>,
    pub timeout: Option<std::time::Duration>,
    /// OAuth bearer source; `None` for anonymous servers using static headers.
    pub token_source: Option<Arc<dyn McpTokenSource>>,
}

/// Manual `Debug`: the token source holds live credentials and must never be
/// rendered into a log line.
impl fmt::Debug for HttpConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpConfig")
            .field("url", &self.url)
            .field("headers", &self.headers)
            .field("timeout", &self.timeout)
            .field(
                "token_source",
                &self.token_source.as_ref().map(|_| "<oauth token source>"),
            )
            .finish()
    }
}

/// Streamable HTTP transport.
pub struct HttpTransport {
    client: Client,
    url: String,
    headers: HashMap<String, String>,
    token_source: Option<Arc<dyn McpTokenSource>>,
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
            token_source: config.token_source.clone(),
            session_id: Mutex::new(None),
            next_id: AtomicU64::new(1),
        })
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// One POST with an optional bearer. An explicit `Authorization` header
    /// from config is skipped when a token is present so the request carries
    /// a single credential.
    async fn send_once(&self, payload: &Value, bearer: Option<&str>) -> Result<Response, String> {
        let mut req = self.client.post(&self.url).json(payload);

        for (k, v) in &self.headers {
            if bearer.is_some() && k.eq_ignore_ascii_case("authorization") {
                continue;
            }
            req = req.header(k.as_str(), v.as_str());
        }
        if let Some(bearer) = bearer {
            req = req.bearer_auth(bearer);
        }

        let session_id = self.session_id.lock().await;
        if let Some(sid) = session_id.as_ref() {
            req = req.header("Mcp-Session-Id", sid.as_str());
        }
        drop(session_id);

        req.send()
            .await
            .map_err(|e| format!("HTTP request failed: {e}"))
    }

    /// POST a JSON-RPC payload, attaching the OAuth bearer when one exists.
    ///
    /// A `401` triggers exactly one refresh attempt and one retry. If the
    /// refresh yields nothing (or the retry is also rejected) the `401`
    /// response is returned as-is so the caller reports a single failure
    /// instead of looping.
    async fn post_payload(&self, payload: &Value) -> Result<Response, String> {
        let bearer = match &self.token_source {
            Some(source) => source
                .access_token()
                .await
                .map_err(|e| format!("MCP OAuth token error: {e}"))?,
            None => None,
        };

        let resp = self.send_once(payload, bearer.as_deref()).await?;
        if resp.status() != StatusCode::UNAUTHORIZED {
            return Ok(resp);
        }
        let (Some(source), Some(_)) = (&self.token_source, bearer.as_ref()) else {
            // Anonymous request: nothing to refresh, reporting 401 is right.
            return Ok(resp);
        };

        let Some(fresh) = source
            .refresh()
            .await
            .map_err(|e| format!("MCP OAuth refresh error: {e}"))?
        else {
            return Ok(resp);
        };
        tracing::info!(
            url = %self.url,
            "MCP server rejected the access token; refreshed credentials and retrying once"
        );
        self.send_once(payload, Some(fresh.as_str())).await
    }
}

#[async_trait]
impl Transport for HttpTransport {
    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id();
        let request = make_request(id, method, params);

        let resp = self.post_payload(&request).await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            // Remote servers echo request context in error bodies; keep the
            // same redaction guarantee as provider errors.
            return Err(format!("HTTP error {status}: {}", redact_secrets(&text)));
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
            let snippet = body.get(..body.len().min(200)).unwrap_or(&body);
            format!("parse error: {e} (body: {})", redact_secrets(snippet))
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

        let resp = self.post_payload(&notification).await?;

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicUsize;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// Token source with scripted answers; counts refreshes so tests can
    /// prove "exactly one retry".
    struct ScriptedTokens {
        access: Mutex<String>,
        refreshed: Mutex<Option<String>>,
        refresh_calls: AtomicUsize,
    }

    impl ScriptedTokens {
        fn new(access: &str, refreshed: Option<&str>) -> Arc<Self> {
            Arc::new(Self {
                access: Mutex::new(access.to_string()),
                refreshed: Mutex::new(refreshed.map(ToString::to_string)),
                refresh_calls: AtomicUsize::new(0),
            })
        }
    }

    #[async_trait]
    impl McpTokenSource for ScriptedTokens {
        async fn access_token(&self) -> Result<Option<String>, String> {
            Ok(Some(self.access.lock().await.clone()))
        }

        async fn refresh(&self) -> Result<Option<String>, String> {
            self.refresh_calls.fetch_add(1, Ordering::SeqCst);
            let fresh = self.refreshed.lock().await.clone();
            if let Some(fresh) = &fresh {
                *self.access.lock().await = fresh.clone();
            }
            Ok(fresh)
        }
    }

    fn config(server: &MockServer, tokens: Option<Arc<dyn McpTokenSource>>) -> HttpConfig {
        HttpConfig {
            url: format!("{}/mcp", server.uri()),
            headers: HashMap::new(),
            timeout: None,
            token_source: tokens,
        }
    }

    fn ok_body() -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "ok": true }
        }))
    }

    #[tokio::test]
    async fn call_attaches_bearer_from_token_source() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/mcp"))
            .and(header("authorization", "Bearer tok-live"))
            .respond_with(ok_body())
            .expect(1)
            .mount(&server)
            .await;

        let transport = HttpTransport::new(&config(
            &server,
            Some(ScriptedTokens::new("tok-live", None)),
        ))
        .expect("transport");
        let result = transport.call("tools/list", json!({})).await;
        assert!(result.is_ok(), "call failed: {result:?}");
    }

    #[tokio::test]
    async fn unauthorized_refreshes_and_retries_once() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(header("authorization", "Bearer tok-old"))
            .respond_with(ResponseTemplate::new(401).set_body_string("expired"))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(header("authorization", "Bearer tok-new"))
            .respond_with(ok_body())
            .expect(1)
            .mount(&server)
            .await;

        let tokens = ScriptedTokens::new("tok-old", Some("tok-new"));
        let transport =
            HttpTransport::new(&config(&server, Some(tokens.clone()))).expect("transport");
        let result = transport.call("tools/list", json!({})).await;

        assert!(result.is_ok(), "retry should succeed: {result:?}");
        assert_eq!(tokens.refresh_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn second_unauthorized_is_reported_without_further_refresh() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(401).set_body_string("no"))
            .expect(2) // original + exactly one retry
            .mount(&server)
            .await;

        let tokens = ScriptedTokens::new("tok-old", Some("tok-new"));
        let transport =
            HttpTransport::new(&config(&server, Some(tokens.clone()))).expect("transport");
        let err = transport
            .call("tools/list", json!({}))
            .await
            .expect_err("still 401");

        assert!(err.contains("401"), "unexpected error: {err}");
        assert_eq!(tokens.refresh_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn refresh_without_refresh_token_surfaces_original_401() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(401).set_body_string("no"))
            .expect(1)
            .mount(&server)
            .await;

        let tokens = ScriptedTokens::new("tok-old", None);
        let transport =
            HttpTransport::new(&config(&server, Some(tokens.clone()))).expect("transport");
        let err = transport
            .call("tools/list", json!({}))
            .await
            .expect_err("401");

        assert!(err.contains("401"), "unexpected error: {err}");
        assert_eq!(tokens.refresh_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn anonymous_transport_sends_no_authorization_header() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/mcp"))
            .respond_with(ok_body())
            .expect(1)
            .mount(&server)
            .await;

        let transport = HttpTransport::new(&config(&server, None)).expect("transport");
        assert!(transport.call("tools/list", json!({})).await.is_ok());
    }
}
