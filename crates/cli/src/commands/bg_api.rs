//! `/daemon/bg` 端点与 daemon 侧 BgHub（Batch 7.2 M3，RFC
//! batch7_rfc_daemon_automations.md §D3「TUI 的 /bg 与 REPL 的 /bg 改查
//! daemon 的 BgManager」+ §D8 M3 行「BgManager 上移 daemon」）。
//!
//! 背景：M2 之前 BgManager 是每 REPL/TUI 进程一份（repl.rs:47 现状），
//! REPL 退出即丢 bg 任务（RFC 点名的既有缺陷）。上移后 bg 任务跑在 daemon
//! 进程里：REPL/TUI attach 模式的 /bg 经 `/daemon/bg` 薄客户端操作，任务
//! 跨端存活；daemon stop 排空经 agent 锁判 busy 等待在途 bg run（与
//! automation/turn 同一 busy 判定），`--force` 才取消全部。
//!
//! 权限面与 automation 同款：IPC 面直通（DACL 仅当前用户），TCP 面叠
//! `webui::require_session`——bg spawn 会以 daemon 的 provider 凭据跑
//! prompt，不能对 loopback 裸露。

use dtcloud_code_core::bg_session::{BgManager, BgStatus};
use std::sync::Arc;
use tokio::sync::Mutex;

type ApiError = (axum::http::StatusCode, axum::Json<serde_json::Value>);

/// bg spawn 的失败语义：满槽（并发可控）与会话池故障分开上报。
#[derive(Debug)]
pub(crate) enum BgSpawnError {
    SlotsFull,
    Pool(String),
}

/// daemon 侧 bg 运行态：BgManager 句柄 + 完成回报管道。
/// spawn 的 agent 由 [`SessionManager::create_new`] 提供（daemon 进程内
/// 会话池，与 chat/automation 同池——stop 排空据 agent 锁判 busy）。
pub(crate) struct BgHub {
    manager: Arc<Mutex<BgManager>>,
    tx: tokio::sync::mpsc::UnboundedSender<(usize, BgStatus)>,
    manager_pool: Arc<dtcloud_code_core::session_manager::SessionManager>,
}

/// bg spawn 的可选定制（工单① 切片 2：subagent preset 经 `/daemon/bg` 落地）。
/// 缺省 `Default` 完全等价于旧行为（会话池默认配置）。
#[derive(Debug, Default, Clone)]
pub(crate) struct BgSpawnOptions {
    /// 覆盖会话池默认 system prompt（subagent 类型预设由调用方决定）。
    pub system_prompt: Option<String>,
    /// 只读沙箱根：Some(root) 时构 `Sandbox::from_config(root, &[],&[],&[])`
    /// （全只读）。**必须是调用方显式传入的工作区根**——daemon 进程的 cwd
    /// 与调用方 workspace 可能不同（长驻进程），不得隐式用 daemon cwd。
    pub read_only_root: Option<String>,
    /// 覆盖单轮最大步数。
    pub max_steps: Option<u32>,
}

impl BgHub {
    /// 装配：启动完成回报泵（completion channel → manager.update_status，
    /// 让任务终态落回会话表，范式同 REPL bg_rx 循环）。
    #[must_use]
    pub fn new(manager_pool: Arc<dtcloud_code_core::session_manager::SessionManager>) -> Arc<Self> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let manager = Arc::new(Mutex::new(BgManager::new()));
        let pump_manager = Arc::clone(&manager);
        tokio::spawn(async move {
            while let Some((id, status)) = rx.recv().await {
                pump_manager.lock().await.update_status(id, status);
            }
        });
        Arc::new(Self {
            manager,
            tx,
            manager_pool,
        })
    }

    /// 新建一个 bg 会话并在 daemon 内跑 prompt。满槽（16）返回
    /// [`BgSpawnError::SlotsFull`]；会话池创建失败返回 [`BgSpawnError::Pool`]
    /// （二者语义不同：前者 409，后者 5xx——评审「值得考虑」#2：不把
    /// create_new 失败混报成 slots full）。满槽判定与 spawn 在同一锁
    /// 临界区内，并发 spawn 不会越过 16 上限。
    pub async fn spawn(
        &self,
        prompt: String,
        options: BgSpawnOptions,
    ) -> Result<usize, BgSpawnError> {
        let mut manager = self.manager.lock().await;
        if manager.is_full() {
            return Err(BgSpawnError::SlotsFull);
        }
        let (_sid, agent) = self
            .manager_pool
            .create_new()
            .await
            .map_err(|e| BgSpawnError::Pool(e.to_string()))?;
        // 定制池内 agent（subagent preset）：create_new 不接定制参数，
        // 用后置 setter 注入（Agent::set_system_prompt/set_sandbox/set_max_steps）。
        {
            let mut guard = agent.lock().await;
            if let Some(system_prompt) = options.system_prompt {
                guard.set_system_prompt(system_prompt);
            }
            if let Some(root) = options.read_only_root {
                let sandbox = dtcloud_code_permission::Sandbox::from_config(&root, &[], &[], &[]);
                guard.set_sandbox(Some(std::sync::Arc::new(sandbox)));
            }
            if let Some(max_steps) = options.max_steps {
                guard.set_max_steps(max_steps);
            }
        }
        Ok(manager.spawn(prompt, agent, self.tx.clone()))
    }

    /// 快照：id 升序，状态映射为字符串（error 带原因单列）。
    pub async fn list(&self) -> Vec<(usize, String, String, Option<String>)> {
        let manager = self.manager.lock().await;
        manager
            .list()
            .iter()
            .map(|s| match &s.status {
                BgStatus::Running => (s.id, s.prompt.clone(), "running".to_string(), None),
                BgStatus::Done => (s.id, s.prompt.clone(), "done".to_string(), None),
                BgStatus::Error(e) => {
                    (s.id, s.prompt.clone(), "error".to_string(), Some(e.clone()))
                }
            })
            .collect()
    }

    /// 协作取消（trip agent cancel token + abort 兜底）。
    pub async fn cancel(&self, id: usize) -> bool {
        self.manager.lock().await.cancel(id)
    }

    /// 丢弃会话（在途任务一并取消/中止）。`BgManager::drop` 与内建析构
    /// 同名，走全限定路径避免方法解析落到 `Drop::drop`（E0040）。
    pub async fn drop_session(&self, id: usize) -> bool {
        let mut manager = self.manager.lock().await;
        dtcloud_code_core::bg_session::BgManager::drop(&mut manager, id)
    }

    /// `--force` stop 用：取消全部在途 bg（排空路径本就 abort 语义）。
    pub async fn cancel_all(&self) {
        let mut manager = self.manager.lock().await;
        let ids: Vec<usize> = manager.list().iter().map(|s| s.id).collect();
        for id in ids {
            manager.cancel(id);
        }
    }
}

/// 挂载 bg 端点。`tcp_face` 决定是否叠加 session 鉴权（同 automation_api）。
pub(crate) fn bg_routes(hub: Arc<BgHub>, tcp_face: bool) -> axum::Router {
    let router = axum::Router::new()
        .route(
            "/daemon/bg",
            axum::routing::get(list_bg_handler).post(spawn_bg_handler),
        )
        .route(
            "/daemon/bg/{id}/cancel",
            axum::routing::post(cancel_bg_handler),
        )
        .route("/daemon/bg/{id}", axum::routing::delete(drop_bg_handler))
        .layer(axum::Extension(hub));
    if tcp_face {
        router.layer(axum::middleware::from_fn(crate::webui::require_session))
    } else {
        router
    }
}

async fn list_bg_handler(
    axum::Extension(hub): axum::Extension<Arc<BgHub>>,
) -> axum::Json<serde_json::Value> {
    let rows: Vec<serde_json::Value> = hub
        .list()
        .await
        .into_iter()
        .map(|(id, prompt, status, error)| {
            serde_json::json!({ "id": id, "prompt": prompt, "status": status, "error": error })
        })
        .collect();
    axum::Json(serde_json::json!({ "backgrounds": rows }))
}

async fn spawn_bg_handler(
    axum::Extension(hub): axum::Extension<Arc<BgHub>>,
    axum::Json(body): axum::Json<serde_json::Value>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let prompt = body
        .get("prompt")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if prompt.is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "prompt is required" })),
        ));
    }
    // 工单① 切片 2：subagent preset 可选字段（缺省完全等价于旧行为）。
    // read_only_root 由调用方显式传工作区根——不用 daemon cwd（可能不同）。
    let options = BgSpawnOptions {
        system_prompt: body
            .get("system_prompt")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        read_only_root: body
            .get("read_only_root")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        max_steps: body
            .get("max_steps")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32),
    };
    match hub.spawn(prompt.clone(), options).await {
        Ok(id) => Ok(axum::Json(
            serde_json::json!({ "id": id, "prompt": prompt }),
        )),
        Err(BgSpawnError::SlotsFull) => Err((
            axum::http::StatusCode::CONFLICT,
            axum::Json(serde_json::json!({
                "error": "bg slots full (max 16); drop one first"
            })),
        )),
        Err(BgSpawnError::Pool(e)) => {
            tracing::error!(error = %e, "bg spawn: session pool failed");
            Err((
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({
                    "error": "bg spawn failed: session pool unavailable"
                })),
            ))
        }
    }
}

/// `/daemon/bg/{id}/cancel` 与 DELETE 的 id 提取：路径段是无符号整数。
fn parse_id(id: &str) -> Result<usize, ApiError> {
    id.parse::<usize>().map_err(|_| {
        (
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": format!("invalid bg id '{id}'") })),
        )
    })
}

async fn cancel_bg_handler(
    axum::Extension(hub): axum::Extension<Arc<BgHub>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let id = parse_id(&id)?;
    Ok(axum::Json(
        serde_json::json!({ "cancelled": hub.cancel(id).await }),
    ))
}

async fn drop_bg_handler(
    axum::Extension(hub): axum::Extension<Arc<BgHub>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let id = parse_id(&id)?;
    Ok(axum::Json(
        serde_json::json!({ "dropped": hub.drop_session(id).await }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use dtcloud_code_core::agent::Agent;
    use dtcloud_code_core::provider::{Chunk, Provider, Request};
    use dtcloud_code_core::session_manager::{AgentFactory, SessionManager};

    /// 慢速 MockProvider：bg run 在 spawn 后保持 running 一段时间可断言。
    #[derive(Debug)]
    struct SlowProvider;

    #[async_trait::async_trait]
    impl Provider for SlowProvider {
        fn name(&self) -> &str {
            "slow"
        }
        fn model(&self) -> &str {
            "slow-model"
        }
        async fn stream(
            &self,
            _request: Request,
            _cancel: tokio_util::sync::CancellationToken,
        ) -> dtcloud_code_core::error::Result<
            tokio::sync::mpsc::Receiver<dtcloud_code_core::error::Result<Chunk>>,
        > {
            let (tx, rx) = tokio::sync::mpsc::channel(4);
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                let _ = tx.send(Ok(Chunk::TextDelta("done".into()))).await;
            });
            Ok(rx)
        }
    }

    struct TestFactory;
    impl AgentFactory for TestFactory {
        fn build(&self, _session_id: &str) -> dtcloud_code_core::error::Result<Agent> {
            Ok(Agent::new(
                Arc::new(SlowProvider),
                Arc::new(dtcloud_code_core::tool::Registry::new()),
                dtcloud_code_core::agent::AgentConfig::default(),
            ))
        }
    }

    async fn test_hub() -> Arc<BgHub> {
        let manager = SessionManager::new(Arc::new(TestFactory));
        BgHub::new(Arc::new(manager))
    }

    fn bg_app(hub: Arc<BgHub>) -> axum::Router {
        bg_routes(hub, false)
    }

    async fn send(
        app: axum::Router,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> (axum::http::StatusCode, serde_json::Value) {
        let builder = axum::http::Request::builder().method(method).uri(uri);
        let req = match body {
            Some(b) => builder
                .header("content-type", "application/json")
                .body(Body::from(b.to_string()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let res = app.oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = BodyExt::collect(res.into_body()).await.unwrap().to_bytes();
        let v = if bytes.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
        };
        (status, v)
    }

    #[tokio::test]
    async fn spawn_list_cancel_drop_roundtrip() {
        let hub = test_hub().await;
        let app = bg_app(Arc::clone(&hub));

        // 空 list。
        let (code, v) = send(app.clone(), "GET", "/daemon/bg", None).await;
        assert_eq!(code, 200);
        assert_eq!(v["backgrounds"].as_array().unwrap().len(), 0);

        // spawn → running。
        let (code, v) = send(
            app.clone(),
            "POST",
            "/daemon/bg",
            Some(serde_json::json!({ "prompt": "后台整理笔记" })),
        )
        .await;
        assert_eq!(code, 200, "spawn 应成功: {v}");
        let id = v["id"].as_u64().expect("numeric id") as usize;

        // list 出现且 running（SlowProvider 300ms 窗口内）。
        let (code, v) = send(app.clone(), "GET", "/daemon/bg", None).await;
        assert_eq!(code, 200);
        let rows = v["backgrounds"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["status"], "running");

        // cancel → 终态。
        let (code, v) = send(
            app.clone(),
            "POST",
            &format!("/daemon/bg/{id}/cancel"),
            None,
        )
        .await;
        assert_eq!(code, 200);
        assert_eq!(v["cancelled"], true);
        let (_, v) = send(app.clone(), "GET", "/daemon/bg", None).await;
        assert_eq!(v["backgrounds"][0]["status"], "error");
        assert_eq!(v["backgrounds"][0]["error"], "cancelled");

        // drop → 消失。
        let (code, v) = send(app.clone(), "DELETE", &format!("/daemon/bg/{id}"), None).await;
        assert_eq!(code, 200);
        assert_eq!(v["dropped"], true);
        let (_, v) = send(app, "GET", "/daemon/bg", None).await;
        assert_eq!(v["backgrounds"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn invalid_requests_are_rejected() {
        let hub = test_hub().await;
        let app = bg_app(hub);

        // 空 prompt 400。
        let (code, _) = send(
            app.clone(),
            "POST",
            "/daemon/bg",
            Some(serde_json::json!({ "prompt": "  " })),
        )
        .await;
        assert_eq!(code, 400);

        // 非 digital id 400。
        let (code, _) = send(app.clone(), "POST", "/daemon/bg/abc/cancel", None).await;
        assert_eq!(code, 400);

        // 未知 id cancel/drop：幂等 false。
        let (code, v) = send(app.clone(), "POST", "/daemon/bg/99/cancel", None).await;
        assert_eq!(code, 200);
        assert_eq!(v["cancelled"], false);
        let (code, v) = send(app, "DELETE", "/daemon/bg/99", None).await;
        assert_eq!(code, 200);
        assert_eq!(v["dropped"], false);
    }

    /// TCP 面必须持 session（bg spawn 消耗 daemon 凭据，同 automation）。
    #[tokio::test]
    async fn tcp_face_requires_session() {
        let hub = test_hub().await;
        let app = bg_routes(hub, true);
        let (code, _) = send(app, "GET", "/daemon/bg", None).await;
        assert_eq!(code, 401);
    }

    /// 工单① 切片 2：subagent preset 字段（system_prompt / read_only_root /
    /// max_steps）经 `/daemon/bg` 透传不炸、正常入池（IPC 面无 cookie）。
    #[tokio::test]
    async fn spawn_with_subagent_options_is_accepted() {
        let hub = test_hub().await;
        let app = bg_routes(hub, false);
        let workspace = std::env::temp_dir().to_string_lossy().to_string();
        let body = serde_json::json!({
            "prompt": "review subagent task",
            "system_prompt": "You are a code review subagent.",
            "read_only_root": workspace,
            "max_steps": 5
        });
        let (code, v) = send(app, "POST", "/daemon/bg", Some(body)).await;
        assert_eq!(code, 200);
        assert!(v["id"].as_u64().is_some(), "携 options 的 spawn 应正常入池");
    }

    /// status 终态经完成回报泵落回 manager（update_status）。
    #[tokio::test]
    async fn completion_pump_lands_terminal_status() {
        let hub = test_hub().await;
        let id = hub
            .spawn("slow task".to_string(), BgSpawnOptions::default())
            .await
            .expect("slot");
        // SlowProvider 300ms 后 Done；泵将其写回。
        let mut done = false;
        for _ in 0..40 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if hub
                .list()
                .await
                .iter()
                .any(|(i, _, status, _)| *i == id && status == "done")
            {
                done = true;
                break;
            }
        }
        assert!(done, "完成回报泵应把终态写回会话表");
    }
}
