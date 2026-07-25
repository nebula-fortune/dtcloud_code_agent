//! Integration tests for the `serve` command's HTTP routes.
//!
//! These exercise the public `build_app` + `AppState` surface to verify
//! route wiring, JSON shapes, and error handling end-to-end. The agent is
//! constructed with a `MockProvider` so no live API key or network is required.

#[cfg(test)]
mod tests {
    //! End-to-end HTTP route tests using a `MockProvider` so no live API key or
    //! network is required. These exercise the same `build_app` + `AppState`
    //! surface that `serve::serve` uses, going through Axum's tower::ServiceExt
    //! for in-process request handling.

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use dtcloud_code_cli::commands::serve::{build_app, AppState, ServeAgentFactory};
    use dtcloud_code_core::provider::MockProvider;
    use dtcloud_code_core::quota_log::UsageLog;
    use dtcloud_code_core::session_manager::SessionManager;
    use dtcloud_code_core::tool::Registry;
    use dtcloud_code_tool_builtin::all_builtins;
    use http_body_util::BodyExt;
    use std::sync::Arc;
    use tower::ServiceExt;

    fn make_state() -> AppState {
        let provider = Arc::new(MockProvider::new("mock", "mock-model"));
        let mut registry = Registry::new();
        for tool in all_builtins(None) {
            registry.register(tool);
        }
        let registry = Arc::new(registry);
        let config = Arc::new(dtcloud_code_config::Config::default());
        // Inert quota log: HOME is not unset here, so the real default
        // path resolves, but the routes under test never trigger an LLM
        // call that would append to it. /dev/null makes the writes no-ops
        // and keeps tests hermetic.
        let quota_log = Arc::new(UsageLog::open(std::path::PathBuf::from("/dev/null")));
        let factory = Arc::new(ServeAgentFactory {
            provider,
            registry: registry.clone(),
            config: config.clone(),
            system_prompt: String::new(),
            yolo: false,
            max_steps: 1,
            max_subagent_depth: 0,
            context_window: 0,
            auto_mode: false,
            quota_log,
        });
        let manager = Arc::new(SessionManager::with_max_sessions(factory, 32));
        AppState {
            manager,
            registry,
            config,
        }
    }

    async fn body_json(body: Body) -> serde_json::Value {
        let bytes = body.collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap_or_else(
            |_| serde_json::json!({ "_raw": String::from_utf8_lossy(&bytes).to_string() }),
        )
    }

    #[tokio::test]
    async fn root_returns_index_html() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(ct.starts_with("text/html"), "got content-type: {ct}");
        let body = body_json(resp.into_body()).await;
        let html = body
            .get("_raw")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        assert!(html.contains("DTCloud 编程智能体"));
    }

    #[tokio::test]
    async fn health_returns_ok_with_version() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["status"], "ok");
        assert!(json["version"].is_string());
    }

    #[tokio::test]
    async fn tools_lists_all_built_in_tools() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/tools")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        let tools = json["tools"].as_array().expect("tools must be array");
        // Built-in crate registers 19 tools.
        assert!(
            tools.len() >= 19,
            "expected at least 19 tools, got {}: {:?}",
            tools.len(),
            tools
        );
        let names: Vec<&str> = tools.iter().filter_map(|v| v.as_str()).collect();
        for expected in [
            "read_file",
            "write_file",
            "edit_file",
            "Bash",
            "ls",
            "glob",
            "grep",
            "remember",
            "recall",
            "forget",
        ] {
            assert!(
                names.contains(&expected),
                "expected tool `{expected}` in /api/tools, got: {names:?}"
            );
        }
    }

    #[tokio::test]
    async fn chat_empty_message_returns_error_json() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/chat")
                    .header("content-type", "application/json")
                    .header("x-session-id", "test-session")
                    .body(Body::from(r#"{"message":"   "}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["error"], "empty message");
        assert_eq!(json["reply"], "");
    }

    #[tokio::test]
    async fn chat_stream_empty_message_returns_sse_error_event() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/chat/stream")
                    .header("content-type", "application/json")
                    .header("x-session-id", "test-session")
                    .body(Body::from(r#"{"message":""}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(ct.starts_with("text/event-stream"), "got ct: {ct}");

        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8_lossy(&bytes);
        assert!(body.contains("event: error"), "got body: {body}");
        assert!(body.contains("empty message"), "got body: {body}");
    }

    #[tokio::test]
    async fn not_found_returns_404() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/this/route/does/not/exist")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // Unknown non-API routes are now SPA-fallback handled: when the SPA
        // bundle is embedded (the normal build path), the response is 200
        // with `index.html` and a CSP header. When the bundle is missing, the
        // response is 404 with the safe `SPA_MISSING_HTML` (no inline JS).
        let status = resp.status();
        assert!(
            status == StatusCode::OK || status == StatusCode::NOT_FOUND,
            "expected 200 (SPA fallback) or 404 (no bundle), got {status}"
        );
    }

    /// Regression: the previous inline HTML fallback ran streamed model
    /// output through `innerHTML` (function `parseMd` in the old
    /// `INDEX_HTML` const). A model could emit `<img onerror=alert(1)>` in a
    /// fenced code block (which was extracted before sanitization) and have
    /// it executed in the browser. The new `SPA_MISSING_HTML` fallback must
    /// contain NO inline scripts and NO legacy markdown parser, and any SPA
    /// response must carry a Content-Security-Policy header.
    #[tokio::test]
    async fn serve_routes_no_fallback() {
        let app = build_app(make_state());

        // 1. SPA-served responses (root or any non-API path) carry a CSP
        //    header restricting scripts to 'self'. This blocks inline
        //    `<script>` execution even if a future regression injects one.
        let resp_root = app
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = resp_root.status();
        let csp = resp_root
            .headers()
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let bytes_root = resp_root.into_body().collect().await.unwrap().to_bytes();
        let html_root = String::from_utf8_lossy(&bytes_root).to_string();

        if status == StatusCode::OK {
            // SPA bundle present — must carry CSP and not contain the old
            // XSS sink function names.
            assert!(
                csp.contains("script-src 'self'"),
                "SPA response must include script-src 'self' CSP, got: {csp}"
            );
            assert!(
                !html_root.contains("function parseMd"),
                "SPA response must not contain the legacy parseMd XSS sink"
            );
        } else {
            // No SPA bundle — must be 404 with the safe error page. NO
            // scripts at all (the old INDEX_HTML had inline `<script>` that
            // was a stored-XSS sink).
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert!(
                !html_root.contains("<script"),
                "SPA-missing fallback must not contain any <script> tag (XSS regression)"
            );
            assert!(
                !html_root.contains("function parseMd"),
                "SPA-missing fallback must not contain legacy parseMd"
            );
        }

        // 2. Same invariants on a non-API, non-root path — either SPA
        //    fallback (200) or 404, both with no `<script>` injection points.
        let resp_random = app
            .oneshot(
                Request::builder()
                    .uri("/no/such/route/here")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status2 = resp_random.status();
        let bytes = resp_random.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8_lossy(&bytes).to_string();
        assert!(
            status2 == StatusCode::OK || status2 == StatusCode::NOT_FOUND,
            "expected 200 or 404 for unknown path, got {status2}"
        );
        assert!(
            !body.contains("function parseMd"),
            "unknown-path response must not contain legacy parseMd XSS sink"
        );
    }

    #[tokio::test]
    async fn health_works_under_concurrent_load() {
        // Smoke test for thread-safety: 16 parallel requests on the same Router.
        let app = build_app(make_state());
        let mut handles = Vec::new();
        for _ in 0..16 {
            let app = app.clone();
            handles.push(tokio::spawn(async move {
                app.oneshot(
                    Request::builder()
                        .uri("/api/health")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
            }));
        }
        for h in handles {
            let resp = h.await.unwrap().unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
        }
    }
}
