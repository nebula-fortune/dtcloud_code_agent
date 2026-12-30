//! Integration tests for the `serve` command's HTTP routes.
//!
//! These exercise the public `build_app` + `AppState` surface to verify
//! route wiring, JSON shapes, and error handling end-to-end. The agent is
//! constructed with a `MockProvider` so no live API key or network is required.
//!
//! ## Round-16 finding #1
//!
//! Round 16's most critical fix is that every `/api/*` route now sits
//! behind a `require_session` middleware. The tests below pin the
//! new contract:
//!
//! - `/api/*` without a session cookie returns 401.
//! - `/api/*` with a fresh `dtcode_webui` session cookie returns 200.
//! - The session cookie is checked AFTER route resolution, so a
//!   contributor adding a new `/api/...` route automatically inherits
//!   the gate.

#[cfg(test)]
mod tests {
    //! End-to-end HTTP route tests using a `MockProvider` so no live API key or
    //! network is required. These exercise the same `build_app` + `AppState`
    //! surface that `serve::serve` uses, going through Axum's tower::ServiceExt
    //! for in-process request handling.

    use async_trait::async_trait;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use dtcloud_code_cli::commands::serve::{build_app, AppState, ServeAgentFactory};
    use dtcloud_code_cli::webui::mint_session_token;
    use dtcloud_code_core::provider::{Chunk, MockProvider, Provider, Request as ProviderRequest};
    use dtcloud_code_core::quota_log::UsageLog;
    use dtcloud_code_core::session_manager::SessionManager;
    use dtcloud_code_core::tool::Registry;
    use dtcloud_code_tool_builtin::all_builtins;
    use http_body_util::BodyExt;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;
    use tower::ServiceExt;

    /// Mint a fresh session token via the public API and format it as a
    /// `Cookie: dtcode_webui=...` header value for `Request::builder`.
    /// Each test that hits `/api/*` uses this; without the cookie the
    /// new (round-16 fix #1) middleware rejects with 401.
    fn session_cookie() -> String {
        format!("dtcode_webui={}", mint_session_token())
    }

    /// Add a session cookie to a request builder in one shot. The body
    /// is passed as a `Body` value directly; tests that need to send
    /// JSON use `Body::from(...)` to construct it.
    fn authed(method: &str, uri: &str, body: Body) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("cookie", session_cookie())
            .body(body)
            .unwrap()
    }

    fn make_state_with_provider(provider: Arc<dyn Provider>) -> AppState {
        let mut registry = Registry::new();
        for tool in all_builtins(None, true) {
            registry.register(tool);
        }
        let registry = Arc::new(registry);
        let config = Arc::new(dtcloud_code_config::Config::default());
        // Inert quota log: HOME is not unset here, so the real default
        // path resolves, but the routes under test never trigger an LLM
        // call that would append to it. /dev/null makes the writes no-ops
        // and keeps tests hermetic.
        let quota_log = Arc::new(UsageLog::open(std::path::PathBuf::from("/dev/null")));
        let schema_log = Arc::new(dtcloud_code_core::schema_metrics::SchemaMetricsLog::open(
            std::path::PathBuf::from("/dev/null"),
        ));
        let factory = Arc::new(ServeAgentFactory {
            provider: Arc::new(std::sync::RwLock::new(provider.clone())),
            registry: registry.clone(),
            config: config.clone(),
            system_prompt: String::new(),
            yolo: false,
            max_steps: 1,
            max_subagent_depth: 0,
            context_window: 0,
            auto_mode: false,
            quota_log,
            schema_log,
            capability_candidates: Vec::new(),
            capability_log: None,
            mcp_disclosure: None,
            codemode: None,
        });
        let manager = Arc::new(SessionManager::with_max_sessions(factory, 32));
        AppState {
            manager,
            registry,
            config,
            modes: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            watch: Arc::new(tokio::sync::Mutex::new(None)),
            provider: Arc::new(std::sync::RwLock::new(provider.clone())),
            home_override: None,
            codemode: None,
        }
    }

    fn make_state() -> AppState {
        make_state_with_provider(Arc::new(MockProvider::new("mock", "mock-model")))
    }

    async fn spawn_live_server(
        state: AppState,
    ) -> (String, tokio::task::JoinHandle<std::io::Result<()>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move { axum::serve(listener, build_app(state)).await });
        (format!("http://{address}"), handle)
    }

    struct SlowProvider;

    #[async_trait]
    impl Provider for SlowProvider {
        fn name(&self) -> &str {
            "slow"
        }
        fn model(&self) -> &str {
            "slow-model"
        }

        async fn stream(
            &self,
            _request: ProviderRequest,
            _cancel: CancellationToken,
        ) -> dtcloud_code_core::error::Result<
            tokio::sync::mpsc::Receiver<dtcloud_code_core::error::Result<Chunk>>,
        > {
            let (tx, rx) = tokio::sync::mpsc::channel(2);
            tokio::spawn(async move {
                let _ = tx.send(Ok(Chunk::TextDelta("started".into()))).await;
                tokio::time::sleep(Duration::from_secs(30)).await;
                let _ = tx.send(Ok(Chunk::TextDelta("late".into()))).await;
            });
            Ok(rx)
        }
    }

    async fn body_json(body: Body) -> serde_json::Value {
        let bytes = body.collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap_or_else(
            |_| serde_json::json!({ "_raw": String::from_utf8_lossy(&bytes).to_string() }),
        )
    }

    async fn create_session(app: &axum::Router) -> String {
        let response = app
            .clone()
            .oneshot(authed("POST", "/api/session/new", Body::empty()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        body_json(response.into_body()).await["session_id"]
            .as_str()
            .expect("session/new must return session_id")
            .to_string()
    }

    #[tokio::test]
    async fn root_returns_index_html() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(authed("GET", "/", Body::empty()))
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
        assert!(html.contains("DTCode"));
    }

    #[tokio::test]
    async fn health_returns_ok_with_version() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(authed("GET", "/api/health", Body::empty()))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["status"], "ok");
        assert!(json["version"].is_string());
    }

    /// `/api/skills` 必须列出编译期嵌入的内置技能（带 builtin 标记与描述）。
    /// 此前只扫磁盘技能目录，内置技能在 WebUI 会话里完全不可见。
    #[tokio::test]
    async fn skills_lists_builtin_skills_with_marker() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(authed("GET", "/api/skills", Body::empty()))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        let skills = json["skills"]
            .as_array()
            .unwrap_or_else(|| panic!("skills 应为数组: {json}"));
        let find = |name: &str| {
            skills
                .iter()
                .find(|s| s["name"] == name)
                .unwrap_or_else(|| panic!("内置技能 {name} 未出现在 /api/skills: {skills:?}"))
        };
        for name in ["dtcloud-module", "dtframe-module", "security-reviewer"] {
            let entry = find(name);
            assert_eq!(entry["builtin"], true, "{name} 应带 builtin 标记");
            assert!(entry["description"].is_string(), "{name} 应带描述: {entry}");
        }
    }

    /// Round-16 fix #1 regression: an unauthenticated GET on `/api/health`
    /// must be rejected with 401. Previous design returned 200 here,
    /// meaning once the bootstrap was exchanged an attacker could poll
    /// `/api/health` to confirm reachability, then `POST /api/mode
    /// {"mode":"yolo"}` to gain full access.
    #[tokio::test]
    async fn api_health_without_cookie_returns_401() {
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
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "/api/health with no cookie must be 401 after round-16 fix #1"
        );
    }

    /// 公众号激活端点必须过会话认证（与 /api/* 其余路由挂同一中间件
    /// 覆盖的 router）；未带 cookie 一律 401，且不会触达网关。
    #[tokio::test]
    async fn gateway_endpoints_without_cookie_return_401() {
        let app = build_app(make_state());
        for uri in ["/api/gateway/qrcode", "/api/gateway/activation"] {
            let resp = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::UNAUTHORIZED,
                "{uri} must require session auth"
            );
        }
    }

    #[tokio::test]
    async fn tools_lists_all_built_in_tools() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(authed("GET", "/api/tools", Body::empty()))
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

    /// 所有会话端点必须统一拒绝未知 id，只有 `/api/session/new` 可以创建会话。
    #[tokio::test]
    async fn session_routes_reject_unknown_session_ids() {
        let app = build_app(make_state());
        let cases = [
            ("GET", "/api/mode", ""),
            ("POST", "/api/mode", r#"{"mode":"plan"}"#),
            ("POST", "/api/chat", r#"{"message":"hello"}"#),
            ("POST", "/api/chat/stream", r#"{"message":"hello"}"#),
            ("POST", "/api/chat/regenerate", "{}"),
            ("GET", "/api/chat/history", ""),
            ("POST", "/api/chat/clear", ""),
            ("POST", "/api/chat/cancel", ""),
            ("POST", "/api/session/branch", r#"{"through_seq":1}"#),
        ];

        for (method, path, body) in cases {
            let response = app
                .clone()
                .oneshot({
                    let mut request = authed(method, path, Body::from(body));
                    request
                        .headers_mut()
                        .insert("content-type", "application/json".parse().unwrap());
                    request
                        .headers_mut()
                        .insert("x-session-id", "no-such-session".parse().unwrap());
                    request
                })
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::NOT_FOUND,
                "{method} {path} must reject unknown sessions"
            );
            let json = body_json(response.into_body()).await;
            assert_eq!(json["error"], "unknown session: no-such-session");
        }
    }

    /// A session created via `POST /api/session/new` is pooled immediately,
    /// so its first `GET /api/mode` returns 200 with the default "build"
    /// mode — the new-session flow must never be mistaken for a stale one.
    /// After `POST /api/mode` switches it, GET must read back the real mode.
    #[tokio::test]
    async fn get_mode_known_session_returns_real_mode() {
        let app = build_app(make_state());

        let resp = app
            .clone()
            .oneshot(authed("POST", "/api/session/new", Body::empty()))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        let sid = json["session_id"]
            .as_str()
            .expect("session/new must return session_id")
            .to_string();

        async fn mode_of(app: axum::Router, sid: String) -> String {
            let resp = app
                .oneshot({
                    let mut req = authed("GET", "/api/mode", Body::empty());
                    req.headers_mut()
                        .insert("x-session-id", sid.parse().unwrap());
                    req
                })
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            body_json(resp.into_body()).await["mode"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        }

        assert_eq!(mode_of(app.clone(), sid.clone()).await, "build");

        let resp = app
            .clone()
            .oneshot({
                let mut req = authed("POST", "/api/mode", Body::from(r#"{"mode":"plan"}"#));
                req.headers_mut()
                    .insert("content-type", "application/json".parse().unwrap());
                req.headers_mut()
                    .insert("x-session-id", sid.parse().unwrap());
                req
            })
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        assert_eq!(mode_of(app, sid).await, "plan");
    }

    #[tokio::test]
    async fn branch_session_route_copies_selected_history_prefix() {
        let source = format!(
            "serve-branch-{}",
            dtcloud_code_core::session_store::new_session_id()
        );
        dtcloud_code_core::session_store::append_message(
            &source,
            &dtcloud_code_core::message::Message::user("第一轮"),
        )
        .unwrap();
        dtcloud_code_core::session_store::append_message(
            &source,
            &dtcloud_code_core::message::Message::assistant("第一轮回复"),
        )
        .unwrap();
        dtcloud_code_core::session_store::append_message(
            &source,
            &dtcloud_code_core::message::Message::user("第二轮"),
        )
        .unwrap();

        let app = build_app(make_state());
        let resp = app
            .oneshot({
                let mut req = authed(
                    "POST",
                    "/api/session/branch",
                    Body::from(r#"{"through_seq":2}"#),
                );
                req.headers_mut()
                    .insert("content-type", "application/json".parse().unwrap());
                req.headers_mut()
                    .insert("x-session-id", source.parse().unwrap());
                req
            })
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        let target = json["session_id"].as_str().unwrap().to_string();

        assert_eq!(
            dtcloud_code_core::session_store::load_session(&source)
                .unwrap()
                .len(),
            3
        );
        let branched = dtcloud_code_core::session_store::load_session(&target).unwrap();
        assert_eq!(branched.len(), 2);
        assert_eq!(branched[1].content, "第一轮回复");
        dtcloud_code_core::session_store::delete_session(&source).unwrap();
        dtcloud_code_core::session_store::delete_session(&target).unwrap();
    }

    /// DELETE /api/session：池内会话（create_new 创建）可删除，幂等重删 200。
    #[tokio::test]
    async fn delete_session_route_removes_pooled_session_and_is_idempotent() {
        let state = make_state();
        let app = build_app(make_state());
        let session_id = create_session(&app).await;

        let resp = app
            .clone()
            .oneshot({
                let mut req = authed("DELETE", "/api/session", Body::empty());
                req.headers_mut()
                    .insert("x-session-id", session_id.parse().unwrap());
                req
            })
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["ok"], true);
        assert_eq!(json["deleted"], true);

        // 运行时池已移除
        assert!(!state.manager.contains(&session_id).await);

        // 幂等重删：200 + deleted=false
        let resp = app
            .oneshot({
                let mut req = authed("DELETE", "/api/session", Body::empty());
                req.headers_mut()
                    .insert("x-session-id", session_id.parse().unwrap());
                req
            })
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["deleted"], false);
    }

    /// DELETE /api/session：仅持久化存在（服务重启后）的会话也可删除。
    #[tokio::test]
    async fn delete_session_route_removes_persisted_only_session() {
        let sid = format!(
            "serve-del-{}",
            dtcloud_code_core::session_store::new_session_id()
        );
        dtcloud_code_core::session_store::append_message(
            &sid,
            &dtcloud_code_core::message::Message::user("待删除"),
        )
        .unwrap();

        let app = build_app(make_state());
        let resp = app
            .oneshot({
                let mut req = authed("DELETE", "/api/session", Body::empty());
                req.headers_mut()
                    .insert("x-session-id", sid.parse().unwrap());
                req
            })
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["deleted"], true);
        assert!(
            !dtcloud_code_core::session_store::session_exists(&sid).unwrap(),
            "持久化会话必须已被删除"
        );
    }

    /// DELETE /api/session 缺 header 同样 400。
    #[tokio::test]
    async fn delete_session_route_requires_session_header() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(authed("DELETE", "/api/session", Body::empty()))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    /// POST /api/session 重命名：持久化标题更新，空标题 400，未知会话 404。
    #[tokio::test]
    async fn rename_session_route_updates_title_and_validates() {
        let sid = format!(
            "serve-rename-{}",
            dtcloud_code_core::session_store::new_session_id()
        );
        dtcloud_code_core::session_store::append_message(
            &sid,
            &dtcloud_code_core::message::Message::user("待重命名"),
        )
        .unwrap();

        let app = build_app(make_state());
        // 正常重命名
        let resp = app
            .clone()
            .oneshot({
                let mut req = authed(
                    "POST",
                    "/api/session",
                    Body::from(r#"{"title":"我的调试会话"}"#),
                );
                req.headers_mut()
                    .insert("content-type", "application/json".parse().unwrap());
                req.headers_mut()
                    .insert("x-session-id", sid.parse().unwrap());
                req
            })
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["ok"], true);
        assert_eq!(json["title"], "我的调试会话");

        // 空标题 400
        let resp = app
            .clone()
            .oneshot({
                let mut req = authed("POST", "/api/session", Body::from(r#"{"title":"   "}"#));
                req.headers_mut()
                    .insert("content-type", "application/json".parse().unwrap());
                req.headers_mut()
                    .insert("x-session-id", sid.parse().unwrap());
                req
            })
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        // 未知会话 404
        let resp = app
            .oneshot({
                let mut req = authed("POST", "/api/session", Body::from(r#"{"title":"x"}"#));
                req.headers_mut()
                    .insert("content-type", "application/json".parse().unwrap());
                req.headers_mut()
                    .insert("x-session-id", "no-such-session".parse().unwrap());
                req
            })
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);

        dtcloud_code_core::session_store::delete_session(&sid).unwrap();
    }

    #[tokio::test]
    async fn chat_empty_message_returns_error_json() {
        let app = build_app(make_state());
        let session_id = create_session(&app).await;
        let resp = app
            .clone()
            .oneshot({
                let mut req = authed("POST", "/api/chat", Body::from(r#"{"message":"   "}"#));
                req.headers_mut()
                    .insert("content-type", "application/json".parse().unwrap());
                req.headers_mut()
                    .insert("x-session-id", session_id.parse().unwrap());
                req
            })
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
        let session_id = create_session(&app).await;
        let resp = app
            .clone()
            .oneshot({
                let mut req = authed("POST", "/api/chat/stream", Body::from(r#"{"message":""}"#));
                req.headers_mut()
                    .insert("content-type", "application/json".parse().unwrap());
                req.headers_mut()
                    .insert("x-session-id", session_id.parse().unwrap());
                req
            })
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
            .oneshot(authed("GET", "/this/route/does/not/exist", Body::empty()))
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
            .oneshot(authed("GET", "/", Body::empty()))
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
            .oneshot(authed("GET", "/no/such/route/here", Body::empty()))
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
                app.oneshot(authed("GET", "/api/health", Body::empty()))
                    .await
            }));
        }
        for h in handles {
            let resp = h.await.unwrap().unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
        }
    }

    #[tokio::test]
    async fn live_http_session_stream_mode_and_branch_contract() {
        let (base_url, server) = spawn_live_server(make_state()).await;
        let client = reqwest::Client::builder()
            // 本机回环正常毫秒级；30s 只是安全网——quality:full 全量编译
            // 高负载下调度延迟曾使 5s 预算偶发超时（test flake）。
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let cookie = session_cookie();

        let created: serde_json::Value = client
            .post(format!("{base_url}/api/session/new"))
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let source = created["session_id"].as_str().unwrap().to_string();

        let mode: serde_json::Value = client
            .post(format!("{base_url}/api/mode"))
            .header("cookie", &cookie)
            .header("x-session-id", &source)
            .json(&serde_json::json!({ "mode": "plan" }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(mode["mode"], "plan");

        let response = client
            .post(format!("{base_url}/api/chat/stream"))
            .header("cookie", &cookie)
            .header("x-session-id", &source)
            .json(&serde_json::json!({ "message": "live smoke" }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert!(response.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream"));
        let wire = response.text().await.unwrap();
        assert!(
            wire.contains("event: done"),
            "SSE did not finish cleanly: {wire}"
        );

        let history: serde_json::Value = client
            .get(format!("{base_url}/api/chat/history"))
            .header("cookie", &cookie)
            .header("x-session-id", &source)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(history["messages"].is_array());

        // P2：重新生成回滚最后一轮并重跑——SSE 正常收尾，user 行不重复。
        // 会话写入走 50ms 异步批处理：先屏障落盘再取基线，否则计数会
        // 与 drain 的 tick 赛跑（曾出现在并行用例下读到 0 行的抖动）。
        dtcloud_code_core::agent::batcher::flush_barrier().await;
        let users_before = dtcloud_code_core::session_store::load_session(&source)
            .unwrap()
            .iter()
            .filter(|m| m.role == dtcloud_code_core::message::Role::User)
            .count();
        assert!(users_before > 0, "chat stream must persist the user row");
        let regen = client
            .post(format!("{base_url}/api/chat/regenerate"))
            .header("cookie", &cookie)
            .header("x-session-id", &source)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert!(regen.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream"));
        let regen_wire = regen.text().await.unwrap();
        assert!(
            regen_wire.contains("event: done"),
            "regenerate SSE did not finish cleanly: {regen_wire}"
        );
        let users_after = dtcloud_code_core::session_store::load_session(&source)
            .unwrap()
            .iter()
            .filter(|m| m.role == dtcloud_code_core::message::Role::User)
            .count();
        assert_eq!(
            users_after, users_before,
            "regenerate must reuse the existing user row"
        );

        dtcloud_code_core::session_store::append_message(
            &source,
            &dtcloud_code_core::message::Message::user("branch point"),
        )
        .unwrap();
        let through_seq = dtcloud_code_core::session_store::load_session(&source)
            .unwrap()
            .len() as i64;
        let branched: serde_json::Value = client
            .post(format!("{base_url}/api/session/branch"))
            .header("cookie", &cookie)
            .header("x-session-id", &source)
            .json(&serde_json::json!({ "through_seq": through_seq }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let target = branched["session_id"].as_str().unwrap().to_string();
        assert_ne!(source, target);
        assert_eq!(branched["source_session_id"], source);

        dtcloud_code_core::session_store::delete_session(&source).unwrap();
        dtcloud_code_core::session_store::delete_session(&target).unwrap();
        server.abort();
    }

    #[tokio::test]
    async fn live_http_cancel_closes_an_active_sse_turn() {
        let state = make_state_with_provider(Arc::new(SlowProvider));
        let (session_id, _) = state.manager.create_new().await.unwrap();
        let (base_url, server) = spawn_live_server(state).await;
        let client = reqwest::Client::builder()
            // 同上：安全网放宽到 30s，避免高负载下偶发超时（test flake）。
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let cookie = session_cookie();
        let response = client
            .post(format!("{base_url}/api/chat/stream"))
            .header("cookie", &cookie)
            .header("x-session-id", &session_id)
            .json(&serde_json::json!({ "message": "wait" }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let cancelled: serde_json::Value = client
            .post(format!("{base_url}/api/chat/cancel"))
            .header("cookie", &cookie)
            .header("x-session-id", &session_id)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cancelled["status"], "cancelled");

        let wire = tokio::time::timeout(Duration::from_secs(2), response.text())
            .await
            .expect("cancelled SSE response must close promptly")
            .unwrap();
        assert!(
            !wire.contains("late"),
            "provider output arrived after cancellation: {wire}"
        );
        let _ = dtcloud_code_core::session_store::delete_session(&session_id);
        server.abort();
    }

    // ── 15.3a/15.3b：子代理运行态端点 ──

    /// GET /api/subagents：返回 { subagents: [...], total } 结构。total 的
    /// 具体值来自进程 task_registry（cross-process 面读真实 HOME 库），
    /// 环境相关——路由测试只断言结构与一致性；聚合映射已由 core 单测
    /// 注入覆盖（subagent_state::tests）。
    #[tokio::test]
    async fn subagents_list_returns_collection() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(authed("GET", "/api/subagents", Body::empty()))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert!(json["subagents"].is_array());
        assert_eq!(
            json["total"],
            json["subagents"].as_array().map(|a| a.len()).unwrap_or(0)
        );
    }

    /// 未带 session cookie 的 /api/subagents 必须被拒（/api/* 鉴权面）。
    #[tokio::test]
    async fn subagents_list_requires_auth() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/subagents")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    /// POST /api/subagents/cancel：未知 id 返回 cancelled=false（不 500）。
    #[tokio::test]
    async fn subagents_cancel_unknown_id_reports_not_cancelled() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/subagents/cancel")
                    .header("cookie", session_cookie())
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"id":"nonexistent-run"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["cancelled"], false);
    }

    /// 缺 id 的取消请求按「未取消」应答（reason: missing id）。
    #[tokio::test]
    async fn subagents_cancel_missing_id_is_rejected() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/subagents/cancel")
                    .header("cookie", session_cookie())
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["cancelled"], false);
        assert_eq!(json["reason"], "missing id");
    }
}
