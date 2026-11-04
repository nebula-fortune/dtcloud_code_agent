//! 面板区端点集成测试：行级内容搜索 / Git 读写 / AI 审查（SSE）。
//!
//! 与 `serve_routes.rs` 相同的 `build_app` + `AppState` 表面；
//! git/搜索/审查处理器接受 `root` 参数（canonicalize 后必须仍在进程
//! cwd 子树内），测试用 cwd 下的 target/panel-tests 一次性目录隔离，
//! 绝不触碰真实仓库。

mod tests {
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
    use tokio_util::sync::CancellationToken;
    use tower::ServiceExt;

    fn session_cookie() -> String {
        format!("dtcode_webui={}", mint_session_token())
    }

    fn authed(method: &str, uri: &str, body: Body) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("cookie", session_cookie())
            .body(body)
            .unwrap()
    }

    /// 携带 JSON content-type 的 POST（axum Json 提取器缺头会 415）。
    fn authed_json_post(uri: &str, json: String) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header("cookie", session_cookie())
            .header("content-type", "application/json")
            .body(Body::from(json))
            .unwrap()
    }

    fn make_state_with_provider(provider: Arc<dyn Provider>) -> AppState {
        let mut registry = Registry::new();
        for tool in all_builtins(None, true) {
            registry.register(tool);
        }
        let registry = Arc::new(registry);
        let config = Arc::new(dtcloud_code_config::Config::default());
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
            provider: Arc::new(std::sync::RwLock::new(provider)),
            home_override: None,
            codemode: None,
        }
    }

    fn make_state() -> AppState {
        make_state_with_provider(Arc::new(MockProvider::new("mock", "mock-model")))
    }

    /// 注入临时 home 的 AppState：rules 全局文件与 memory.db 都解析到
    /// `home` 下，测试绝不读写真实 `$HOME`。
    fn make_state_with_home(home: &std::path::Path) -> AppState {
        let mut state = make_state();
        state.home_override = Some(home.to_path_buf());
        state
    }

    async fn body_json(body: Body) -> serde_json::Value {
        let bytes = body.collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap_or_else(
            |_| serde_json::json!({ "_raw": String::from_utf8_lossy(&bytes).to_string() }),
        )
    }

    /// 在 cwd 子树内创建一次性工作区（处理器的 root 参数要求 canonicalize
    /// 后仍在进程 cwd 内；系统临时目录会被拒绝并回落到 cwd，无法隔离）。
    /// target/ 已被 git 忽略且存在于构建产物树。
    fn scratch_workspace(tag: &str) -> tempfile::TempDir {
        std::fs::create_dir_all("target/panel-tests").unwrap();
        tempfile::Builder::new()
            .prefix(&format!("{tag}-"))
            .tempdir_in("target/panel-tests")
            .unwrap()
    }

    /// 相对 root 参数（正斜杠，可直接放进 URI query）。
    fn root_param(dir: &std::path::Path) -> String {
        let cwd = std::env::current_dir().unwrap();
        let rel = dir.strip_prefix(&cwd).unwrap_or(dir);
        rel.to_string_lossy().replace('\\', "/")
    }

    /// 初始化一个可提交的 scratch git 仓库（配置本地身份）。
    fn init_scratch_repo(dir: &std::path::Path) {
        let run = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "panel-test@example.com"]);
        run(&["config", "user.name", "Panel Test"]);
        std::fs::write(dir.join("a.txt"), "baseline\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "baseline"]);
    }

    #[tokio::test]
    async fn panel_routes_require_session_cookie() {
        let app = build_app(make_state());
        let response = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/git/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn line_search_returns_char_accurate_hits() {
        let workspace = scratch_workspace("search");
        std::fs::write(
            workspace.path().join("a.txt"),
            "你好世界 target 出现\nunrelated\n",
        )
        .unwrap();
        let app = build_app(make_state());
        let uri = format!(
            "/api/search?q=target&case=1&path={}",
            root_param(workspace.path()),
        );
        let response = app
            .oneshot(authed("GET", &uri, Body::empty()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let json = body_json(response.into_body()).await;
        let results = json["results"].as_array().expect("results array");
        assert_eq!(results.len(), 1);
        let hit = &results[0];
        assert_eq!(hit["file"], "a.txt");
        assert_eq!(hit["line"], 1);
        assert_eq!(hit["column"], 6, "列号必须按字符偏移计算（CJK 前缀）");
        assert_eq!(hit["text"], "你好世界 target 出现");
        assert_eq!(hit["before"], "你好世界 ");
    }

    #[tokio::test]
    async fn line_search_rejects_invalid_regex() {
        let workspace = scratch_workspace("search-bad-re");
        std::fs::write(workspace.path().join("a.txt"), "anything\n").unwrap();
        let app = build_app(make_state());
        let uri = format!(
            "/api/search?q=(&regex=1&path={}",
            root_param(workspace.path()),
        );
        let response = app
            .oneshot(authed("GET", &uri, Body::empty()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let json = body_json(response.into_body()).await;
        assert!(
            json["error"].as_str().unwrap().contains("正则表达式无效"),
            "unexpected error body: {json}"
        );
    }

    #[tokio::test]
    async fn git_endpoints_cover_status_stage_diff_commit_discard() {
        let repo = scratch_workspace("git-flow");
        init_scratch_repo(repo.path());
        let root = root_param(repo.path());

        let app = build_app(make_state());

        // info 返回分支与基线提交
        let response = app
            .clone()
            .oneshot(authed(
                "GET",
                &format!("/api/git/info?root={root}"),
                Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let info = body_json(response.into_body()).await;
        assert!(
            !info["branch"].as_str().unwrap_or("").is_empty(),
            "branch must resolve: {info}"
        );
        assert_eq!(info["commits"].as_array().unwrap().len(), 1);

        // 修改已跟踪文件 → status 显示 M 且未暂存
        std::fs::write(repo.path().join("a.txt"), "baseline\nchanged\n").unwrap();
        let response = app
            .clone()
            .oneshot(authed(
                "GET",
                &format!("/api/git/status?root={root}"),
                Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let status = body_json(response.into_body()).await;
        let files = status["files"].as_array().expect("files array");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0]["path"], "a.txt");
        assert_eq!(files[0]["status"], "M");
        assert_eq!(files[0]["staged"], false);
        assert_eq!(files[0]["has_unstaged"], true);

        // diff 含修改行
        let response = app
            .clone()
            .oneshot(authed(
                "GET",
                &format!("/api/git/diff?path=a.txt&root={root}"),
                Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let diff = body_json(response.into_body()).await;
        assert!(diff["diff"].as_str().unwrap().contains("+changed"));

        // 暂存 → status 显示 staged
        let response = app
            .clone()
            .oneshot(authed_json_post(
                &format!("/api/git/stage?root={root}"),
                serde_json::to_string(&serde_json::json!({
                    "paths": ["a.txt"], "root": root
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "stage must succeed");
        let response = app
            .clone()
            .oneshot(authed(
                "GET",
                &format!("/api/git/status?root={root}"),
                Body::empty(),
            ))
            .await
            .unwrap();
        let status = body_json(response.into_body()).await;
        assert_eq!(status["files"][0]["staged"], true);

        // 提交只提交已暂存内容；空提交信息被拒绝
        let response = app
            .clone()
            .oneshot(authed_json_post(
                &format!("/api/git/commit?root={root}"),
                r#"{"message":"  "}"#.to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let response = app
            .clone()
            .oneshot(authed_json_post(
                &format!("/api/git/commit?root={root}"),
                r#"{"message":"panel flow"}"#.to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        // 提交后工作区干净；再放一个未跟踪文件并 discard → 文件被删除
        let response = app
            .clone()
            .oneshot(authed(
                "GET",
                &format!("/api/git/status?root={root}"),
                Body::empty(),
            ))
            .await
            .unwrap();
        let status = body_json(response.into_body()).await;
        assert_eq!(status["files"].as_array().unwrap().len(), 0);

        std::fs::write(repo.path().join("untracked.txt"), "scratch\n").unwrap();
        let response = app
            .clone()
            .oneshot(authed_json_post(
                &format!("/api/git/discard?root={root}"),
                serde_json::to_string(&serde_json::json!({
                    "paths": ["untracked.txt"], "root": root
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let discard = body_json(response.into_body()).await;
        assert_eq!(discard["deleted_untracked"][0], "untracked.txt");
        assert!(!repo.path().join("untracked.txt").exists());
    }

    /// 输出固定 TextDelta 的审查专用 provider。
    struct ReviewProvider;

    #[async_trait]
    impl Provider for ReviewProvider {
        fn name(&self) -> &str {
            "review"
        }
        fn model(&self) -> &str {
            "review-model"
        }
        async fn stream(
            &self,
            _request: ProviderRequest,
            cancel: CancellationToken,
        ) -> dtcloud_code_core::error::Result<
            tokio::sync::mpsc::Receiver<dtcloud_code_core::error::Result<Chunk>>,
        > {
            let (tx, rx) = tokio::sync::mpsc::channel(2);
            tokio::spawn(async move {
                if cancel.is_cancelled() {
                    return;
                }
                let _ = tx
                    .send(Ok(Chunk::TextDelta("审查意见：逻辑正确。".into())))
                    .await;
            });
            Ok(rx)
        }
    }

    async fn collect_sse(response: axum::response::Response) -> String {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8_lossy(&bytes).to_string()
    }

    #[tokio::test]
    async fn review_streams_empty_diff_notice_when_workspace_clean() {
        let repo = scratch_workspace("review-clean");
        init_scratch_repo(repo.path());
        let app = build_app(make_state());
        let response = app
            .oneshot(authed_json_post(
                &format!("/api/review?root={}", root_param(repo.path())),
                r#"{"paths":[]}"#.to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let wire = collect_sse(response).await;
        assert!(
            wire.contains("event: chunk\ndata: 没有检测到代码变更"),
            "expected empty-diff notice in SSE wire: {wire}"
        );
        assert!(
            wire.contains("event: done"),
            "SSE must end with done: {wire}"
        );
    }

    #[tokio::test]
    async fn review_forwards_provider_chunks_over_sse() {
        let repo = scratch_workspace("review-dirty");
        init_scratch_repo(repo.path());
        std::fs::write(repo.path().join("a.txt"), "baseline\ndirty\n").unwrap();
        let app = build_app(make_state_with_provider(Arc::new(ReviewProvider)));
        let response = app
            .oneshot(authed_json_post(
                &format!("/api/review?root={}", root_param(repo.path())),
                r#"{"paths":["a.txt"]}"#.to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let wire = collect_sse(response).await;
        assert!(
            wire.contains("event: chunk\ndata: 审查意见：逻辑正确。"),
            "expected provider text as chunk: {wire}"
        );
        assert!(
            wire.contains("event: done"),
            "SSE must end with done: {wire}"
        );
        assert!(
            !wire.contains("event: error"),
            "unexpected error event: {wire}"
        );
    }

    // ────────────────────────── rules / memories 面板端点 ──────────────────────────

    #[tokio::test]
    async fn rules_and_memories_require_session_cookie() {
        let app = build_app(make_state());
        for (method, uri) in [
            ("GET", "/api/rules"),
            ("POST", "/api/rules"),
            ("POST", "/api/rules/save"),
            ("POST", "/api/rules/delete"),
            ("GET", "/api/memories"),
            ("POST", "/api/memories"),
            ("POST", "/api/memories/delete"),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "{method} {uri} must require session auth"
            );
        }
    }

    #[tokio::test]
    async fn rules_endpoints_cover_crud_and_whitelist() {
        let home = tempfile::tempdir().unwrap();
        let workspace = scratch_workspace("rules");
        let root = root_param(workspace.path());
        let app = build_app(make_state_with_home(home.path()));

        // 创建项目规则
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/rules",
                serde_json::to_string(&serde_json::json!({
                    "name": "AGENTS.md", "content": "project rules", "root": root
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "create must succeed");
        assert!(workspace.path().join("AGENTS.md").exists());

        // 全局规则直接在注入 home 下落盘，列表应同时包含两者（global 在前）。
        let global_path = home.path().join(".dtcloud-code").join("AGENTS.md");
        std::fs::create_dir_all(global_path.parent().unwrap()).unwrap();
        std::fs::write(&global_path, "global rules").unwrap();

        let response = app
            .clone()
            .oneshot(authed(
                "GET",
                &format!("/api/rules?root={root}"),
                Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let list = body_json(response.into_body()).await;
        let rules = list["rules"].as_array().expect("rules array");
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0]["source"], "global");
        assert_eq!(rules[0]["content"], "global rules");
        assert_eq!(
            rules[0]["path"].as_str().unwrap(),
            global_path.to_string_lossy()
        );
        assert_eq!(rules[1]["source"], "project");
        assert_eq!(rules[1]["path"], "AGENTS.md");
        assert_eq!(rules[1]["content"], "project rules");

        // save 覆盖项目规则
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/rules/save",
                serde_json::to_string(&serde_json::json!({
                    "path": "AGENTS.md", "content": "updated", "root": root
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read_to_string(workspace.path().join("AGENTS.md")).unwrap(),
            "updated"
        );

        // save 白名单外路径 → 403
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/rules/save",
                serde_json::to_string(&serde_json::json!({
                    "path": "../outside.md", "content": "x", "root": root
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        // create 已存在 → 409；非白名单名 → 403
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/rules",
                serde_json::to_string(&serde_json::json!({
                    "name": "AGENTS.md", "content": "x", "root": root
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/rules",
                serde_json::to_string(&serde_json::json!({
                    "name": "custom.md", "content": "x", "root": root
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        // 删除全局规则 → 403；删除项目规则 → 200 且文件消失
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/rules/delete",
                serde_json::to_string(&serde_json::json!({
                    "path": global_path.to_string_lossy(), "root": root
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/rules/delete",
                serde_json::to_string(&serde_json::json!({
                    "path": "AGENTS.md", "root": root
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!workspace.path().join("AGENTS.md").exists());
    }

    #[tokio::test]
    async fn memories_endpoints_cover_set_list_delete() {
        let home = tempfile::tempdir().unwrap();
        let app = build_app(make_state_with_home(home.path()));

        // 初始为空
        let response = app
            .clone()
            .oneshot(authed("GET", "/api/memories", Body::empty()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let list = body_json(response.into_body()).await;
        assert_eq!(list["memories"].as_array().unwrap().len(), 0);

        // 空 key → 400
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/memories",
                r#"{"key":"  ","value":"v"}"#.to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        // set → list 可见
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/memories",
                r#"{"key":"editor","value":"vscode"}"#.to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = app
            .clone()
            .oneshot(authed("GET", "/api/memories", Body::empty()))
            .await
            .unwrap();
        let list = body_json(response.into_body()).await;
        let memories = list["memories"].as_array().unwrap();
        assert_eq!(memories.len(), 1);
        assert_eq!(memories[0]["key"], "editor");
        assert_eq!(memories[0]["value"], "vscode");

        // 落盘位置在注入 home 下，不在真实 $HOME
        assert!(home.path().join(".dtcloud-code/memory.db").exists());

        // delete → list 空；重复 delete 幂等成功
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/memories/delete",
                r#"{"key":"editor"}"#.to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = app
            .clone()
            .oneshot(authed_json_post(
                "/api/memories/delete",
                r#"{"key":"editor"}"#.to_string(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = app
            .oneshot(authed("GET", "/api/memories", Body::empty()))
            .await
            .unwrap();
        let list = body_json(response.into_body()).await;
        assert_eq!(list["memories"].as_array().unwrap().len(), 0);
    }
}
