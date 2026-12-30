//! Serve command: start a local web frontend for the agent.

use dtcloud_code_core::error::Result as CoreResult;
use dtcloud_code_core::session_manager::{AgentFactory, SessionManager};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

/// Builds a fully-configured agent per session_id, replicating the assembly
/// done by today's `serve()` startup. Captured deps are Arc-cloned per agent.
pub struct ServeAgentFactory {
    /// 与 `AppState::provider` 共享同一 Arc<RwLock<…>>：switch 热切换写一次，
    /// 之后 build 出的每个新会话都拿到新 provider。
    pub provider: Arc<std::sync::RwLock<Arc<dyn dtcloud_code_core::provider::Provider>>>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub config: Arc<dtcloud_code_config::Config>,
    pub system_prompt: String,
    pub yolo: bool,
    pub max_steps: u32,
    pub max_subagent_depth: u32,
    pub context_window: u32,
    pub auto_mode: bool,
    /// Shared usage log handle. Attached via `with_quota_log` so every
    /// `Chunk::Usage` from the provider is appended to
    /// `~/.dtcloud-code/usage.jsonl`. The same handle is also passed to the
    /// `CheckQuota` tool in `setup_provider_and_registry`; sharing keeps the
    /// tool reads and the agent writes hitting the same file.
    pub quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    /// 能力漏斗候选能力卡（阶段 20）。
    /// Schema metrics log (slice 3c, RFC 4.5).
    pub schema_log: Arc<dtcloud_code_core::schema_metrics::SchemaMetricsLog>,
    pub capability_candidates: Vec<(String, dtcloud_code_core::capabilities::ModelCapabilities)>,
    /// 能力数据采集日志（阶段 20）。None = 不采集。
    pub capability_log: Option<Arc<dtcloud_code_core::capability_log::CapabilityLog>>,
    /// MCP 按需披露目录（[mcp].on_demand 折叠生效时 Some）。
    pub mcp_disclosure: Option<Arc<dtcloud_code_core::mcp_disclosure::McpDisclosure>>,
    pub codemode: Option<dtcloud_code_tool_codemode::CodeModeHandle>,
}

impl AgentFactory for ServeAgentFactory {
    fn build(&self, session_id: &str) -> CoreResult<dtcloud_code_core::agent::Agent> {
        let agent_config = dtcloud_code_core::agent::AgentConfig {
            bg_concurrency: self.config.agent.bg_concurrency,
            allow_nested_bg: self.config.agent.allow_nested_bg,
            max_steps: self.max_steps,
            system_prompt: self.system_prompt.clone(),
            session_id: session_id.to_string(),
            max_subagent_depth: self.max_subagent_depth,
            context_window: self.context_window,
            auto_mode: self.auto_mode,
            cache_warming: self.config.agent.cache_warming,
            quota: self.config.quota.clone(),
            guardian: self.config.guardian.clone(),
            verify: self.config.verify.clone(),
        };
        let agent = super::assemble_agent(
            self.provider
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            self.registry.clone(),
            agent_config,
            super::AgentAssembly {
                yolo: self.yolo,
                subagent_capability: true,
                // Attach the shared usage log so `Chunk::Usage` is appended on
                // every stream. Bug C1: this used to be missing, so serve-side
                // traffic never reached `~/.dtcloud-code/usage.jsonl` and
                // `check_quota` returned zero entries.
                quota_log: Some(Arc::clone(&self.quota_log)),
                schema_log: Some(Arc::clone(&self.schema_log)),
                routing: true,
                // 阶段 20：注入能力漏斗候选 + 采集日志 + 能力路由配置
                capability_candidates: self.capability_candidates.clone(),
                capability_log: self.capability_log.clone(),
                mcp_disclosure: self.mcp_disclosure.clone(),
                codemode: self.codemode.clone(),
                capabilities: true,
                ..super::AgentAssembly::new(&self.config)
            },
        );
        Ok(agent)
    }
}

/// Shared state for the web server: a per-session agent pool (no single global agent).
#[derive(Clone)]
pub struct AppState {
    pub manager: Arc<SessionManager>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub config: Arc<dtcloud_code_config::Config>,
    pub modes: Arc<AsyncMutex<HashMap<String, String>>>,
    /// serve 级唯一活跃 watch（/watch 服务化）：句柄 + 最近执行记录，
    /// 供 WebUI 轮询状态。
    pub watch: Arc<AsyncMutex<Option<ActiveWatch>>>,
    /// 审查（/api/review）等面板级 LLM 调用直接复用会话同款 provider，
    /// 不再各自装配。
    ///
    /// 共享可变 cell（与 `ServeAgentFactory::provider` 指向同一 Arc）：设置中心
    /// `POST /api/model/switch` 热切换时一次写入，新会话工厂与面板复用点同时
    /// 生效。读侧短临界区、跨 await 不持锁，std RwLock 足够。
    pub provider: Arc<std::sync::RwLock<Arc<dyn dtcloud_code_core::provider::Provider>>>,
    /// 面板 home 覆盖：rules 全局文件目录与 memory.db 都按 `$HOME` 解析，
    /// 集成测试注入临时 home 以隔离真实用户数据。生产恒为 None（走
    /// `util::home_dir()` 的真实 home）。
    pub home_override: Option<std::path::PathBuf>,
    /// Code Mode handle (slice 3c): /api/mode hot-switch rebroadcasts
    /// gate + nested guard into it. Shared across sessions by design.
    pub codemode: Option<dtcloud_code_tool_codemode::CodeModeHandle>,
}

/// 活跃的 watch 会话：取消句柄 + 命令 + 最近的执行记录（环形截断）。
pub struct ActiveWatch {
    pub handle: dtcloud_code_core::watch::WatchHandle,
    pub command: String,
    /// 最近执行记录（聚合任务写入，保留最近 20 条；status handler 读取）。
    pub runs: Arc<AsyncMutex<Vec<dtcloud_code_core::watch::WatchRun>>>,
}

async fn prune_session_modes(modes: &AsyncMutex<HashMap<String, String>>, active_ids: &[String]) {
    let active: std::collections::HashSet<&str> = active_ids.iter().map(String::as_str).collect();
    let mut modes = modes.lock().await;
    modes.retain(|sid, _| active.contains(sid.as_str()));
}

/// Header name carrying the session id for session-bearing endpoints.
const SESSION_HEADER: &str = "x-session-id";

/// Extract the required `X-Session-Id` header, or return a 400 error response.
fn require_session_id(
    headers: &axum::http::HeaderMap,
) -> Result<String, (axum::http::StatusCode, axum::Json<serde_json::Value>)> {
    headers
        .get(SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            (
                axum::http::StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({ "error": "missing X-Session-Id" })),
            )
        })
}

pub type ApiError = (axum::http::StatusCode, axum::Json<serde_json::Value>);
type ManagedAgent = Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>;

pub(crate) fn internal_api_error(context: &'static str, error: impl std::fmt::Display) -> ApiError {
    tracing::error!(%error, "{context}");
    (
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        axum::Json(serde_json::json!({ "error": context })),
    )
}

/// 解析一个已经由服务端创建或持久化的会话，禁止请求头隐式创建任意会话。
async fn require_existing_agent(
    state: &AppState,
    session_id: &str,
) -> Result<ManagedAgent, ApiError> {
    if !state.manager.contains(session_id).await {
        let lookup_id = session_id.to_string();
        let persisted = tokio::task::spawn_blocking(move || {
            dtcloud_code_core::session_store::session_exists(&lookup_id)
        })
        .await
        .map_err(|error| {
            (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({
                    "error": format!("session lookup task failed: {error}")
                })),
            )
        })?
        .map_err(|error| {
            (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({
                    "error": format!("session storage lookup failed: {error}")
                })),
            )
        })?;
        // 避免与并发 create_new/get_or_create 竞争时误报不存在。
        if !persisted && !state.manager.contains(session_id).await {
            state.modes.lock().await.remove(session_id);
            return Err((
                axum::http::StatusCode::NOT_FOUND,
                axum::Json(
                    serde_json::json!({ "error": format!("unknown session: {session_id}") }),
                ),
            ));
        }
    }
    state
        .manager
        .get_or_create(session_id)
        .await
        .map_err(|error| {
            (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({ "error": error.to_string() })),
            )
        })
}

/// Create a new session. POST /api/session/new -> { "session_id": "..." }.
async fn new_session_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    match state.manager.create_new().await {
        Ok((id, _agent)) => Ok(axum::Json(serde_json::json!({ "session_id": id }))),
        Err(e) => Err((
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({ "error": format!("{e}") })),
        )),
    }
}

#[derive(serde::Deserialize)]
struct BranchSessionRequest {
    through_seq: i64,
}

/// 从当前会话的指定历史消息创建独立分支。
async fn branch_session_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::Json(body): axum::Json<BranchSessionRequest>,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let source_id = require_session_id(&headers)?;
    require_existing_agent(&state, &source_id).await?;
    let branch_source = source_id.clone();
    let target_id = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::session_store::branch_session(&branch_source, body.through_seq)
    })
    .await
    .map_err(|error| {
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({ "error": error.to_string() })),
        )
    })?
    .map_err(|error| {
        let status = match error.kind() {
            std::io::ErrorKind::NotFound => axum::http::StatusCode::NOT_FOUND,
            std::io::ErrorKind::InvalidInput => axum::http::StatusCode::BAD_REQUEST,
            _ => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            axum::Json(serde_json::json!({ "error": error.to_string() })),
        )
    })?;

    state
        .manager
        .get_or_create(&target_id)
        .await
        .map_err(|error| {
            (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({ "error": error.to_string() })),
            )
        })?;
    let source_mode = state.modes.lock().await.get(&source_id).cloned();
    if let Some(mode) = source_mode {
        state.modes.lock().await.insert(target_id.clone(), mode);
    }
    Ok(axum::Json(serde_json::json!({
        "session_id": target_id,
        "source_session_id": source_id,
        "through_seq": body.through_seq,
    })))
}

/// 删除会话。DELETE /api/session（X-Session-Id 头指定目标）。
///
/// 先中止运行中的 turn（与 /api/chat/cancel 同范式），再走
/// `SessionManager::delete`（池内驱逐 + 持久化删除，turn 进行中会拒绝）。
/// busy（409）时客户端可重试；会话不存在直接幂等成功。
async fn delete_session_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let session_id = require_session_id(&headers)?;
    // 存在性预检：持久层与运行时池都不在则幂等 200（与 list 语义一致，
    // 避免重复删除报错）；存在则先取消进行中的 turn。
    let persisted = tokio::task::spawn_blocking({
        let id = session_id.clone();
        move || dtcloud_code_core::session_store::session_exists(&id)
    })
    .await
    .map_err(|error| internal_api_error("会话查询任务异常", error))?
    .map_err(|error| internal_api_error("无法查询会话存储", error))?;
    let in_pool = state.manager.contains(&session_id).await;
    if !persisted && !in_pool {
        state.modes.lock().await.remove(&session_id);
        return Ok(axum::Json(
            serde_json::json!({ "ok": true, "deleted": false }),
        ));
    }
    if persisted && !in_pool {
        // 池里没有：直接删持久化数据（无需驱逐）；顺带满理 modes 残留。
        let id = session_id.clone();
        tokio::task::spawn_blocking(move || dtcloud_code_core::session_store::delete_session(&id))
            .await
            .map_err(|error| internal_api_error("会话删除任务异常", error))?
            .map_err(|error| internal_api_error("无法删除会话存储", error))?;
        state.modes.lock().await.remove(&session_id);
        return Ok(axum::Json(
            serde_json::json!({ "ok": true, "deleted": true }),
        ));
    }
    // 在运行时池中：先中止进行中的 turn（abort 后锁立即可用），再 delete。
    crate::webui::abort_turn(&session_id);
    if !state.manager.delete(&session_id).await {
        return Err((
            axum::http::StatusCode::CONFLICT,
            axum::Json(serde_json::json!({
                "error": "session busy: turn in progress, retry after cancel"
            })),
        ));
    }
    state.modes.lock().await.remove(&session_id);
    Ok(axum::Json(
        serde_json::json!({ "ok": true, "deleted": true }),
    ))
}

#[derive(serde::Deserialize)]
struct RenameSessionRequest {
    title: String,
}

/// 重命名会话。POST /api/session（X-Session-Id 头指定目标，body {"title"}）。
///
/// 复用存储层现成的 `set_session_title`（sessions.title 列已存在，AI 自动
/// 起名同走此路径；ai_named=1 会阻止后续 AI 改写用户手改的名字）。
/// 标题钳制到 80 字符；会话不存在返回 404。
async fn rename_session_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::Json(body): axum::Json<RenameSessionRequest>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let session_id = require_session_id(&headers)?;
    let title = body.title.trim().chars().take(80).collect::<String>();
    if title.is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "title must not be empty" })),
        ));
    }
    // 存在性预检（与 delete 同范式）：池或持久层任一存在即继续
    let persisted = tokio::task::spawn_blocking({
        let id = session_id.clone();
        move || dtcloud_code_core::session_store::session_exists(&id)
    })
    .await
    .map_err(|error| internal_api_error("会话查询任务异常", error))?
    .map_err(|error| internal_api_error("无法查询会话存储", error))?;
    if !persisted && !state.manager.contains(&session_id).await {
        return Err((
            axum::http::StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({ "error": format!("unknown session: {session_id}") })),
        ));
    }
    let rename_id = session_id.clone();
    let rename_title = title.clone();
    tokio::task::spawn_blocking(move || {
        dtcloud_code_core::session_store::set_session_title(&rename_id, &rename_title)
    })
    .await
    .map_err(|error| internal_api_error("会话重命名任务异常", error))?
    .map_err(|error| internal_api_error("无法重命名会话", error))?;
    Ok(axum::Json(
        serde_json::json!({ "ok": true, "title": title }),
    ))
}

/// Run the web server.
/// Ctrl-C graceful shutdown for `serve` (batch 7.2 M0 fix: serve used to
/// drop in-flight connections on Ctrl-C; now axum drains active requests
/// before exiting).
async fn serve_shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("serve: Ctrl-C received, draining in-flight requests");
}

/// serve 与 daemon 共用的运行态装配（M1b 自 serve() 抽出，RFC
/// batch7_rfc_daemon_automations.md §D2：daemon 进程内嵌同一套
/// SessionManager/AppState/Router，不并行两套宿主）。
pub(crate) async fn assemble_serve_state(
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
    auto: bool,
) -> anyhow::Result<AppState> {
    // Load config; if no API key is configured and we're on a TTY, guide the
    // user through entering one instead of bailing.
    let config = crate::commands::ensure_providers_or_guide(model_override)?;

    // Shared agent prelude (see `commands::setup_provider_and_registry`).
    let setup = crate::commands::setup_provider_and_registry(
        &config,
        dtcloud_code_core::remote::active_target(),
    )
    .await?;
    let provider = setup.provider;
    let registry = setup.registry;
    let provider_entry = setup.provider_entry;
    let quota_log = setup.quota_log;

    // DT-AI-Free 档位探测（best-effort，见 core::gateway_probe）：活跃通道是
    // 内置免费通道时，用缓存/实测刷新 /model 切换清单。任何失败静默保留
    // 静态清单，且整体受预算约束——装配路径不允许被探测拖死。
    let mut config = config;
    if dtcloud_code_config::is_builtin_free(&provider_entry) {
        let probe_budget =
            std::time::Duration::from_secs(dtcloud_code_core::gateway_probe::REFRESH_BUDGET_SECS);
        let refresh = async {
            if let Some(entry) = config
                .providers
                .iter_mut()
                .find(|p| p.name == provider_entry.name)
            {
                dtcloud_code_core::gateway_probe::refresh_entry_models(entry).await;
            }
        };
        if tokio::time::timeout(probe_budget, refresh).await.is_err() {
            tracing::debug!("gateway probe: assembly budget exceeded, skipped");
        }
    }

    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    let vision_notice = super::build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }

    // 共享 provider cell：工厂（新会话）与 AppState（面板复用点）指向同一
    // Arc，`POST /api/model/switch` 热切换一次写入两端同时生效。
    let provider_cell = Arc::new(std::sync::RwLock::new(provider));
    let factory = Arc::new(ServeAgentFactory {
        provider: Arc::clone(&provider_cell),
        registry: registry.clone(),
        config: Arc::new(config.clone()),
        system_prompt,
        yolo,
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: config.agent.context_window,
        auto_mode: auto || config.agent.auto_mode,
        quota_log: Arc::clone(&quota_log),
        schema_log: super::schema_metrics_log(),
        capability_candidates: setup.capability_candidates.clone(),
        capability_log: setup.capability_log.clone(),
        mcp_disclosure: setup.mcp_disclosure.clone(),
        codemode: setup.codemode.clone(),
    });
    let manager = Arc::new(SessionManager::with_max_sessions(factory, 32));

    Ok(AppState {
        manager,
        registry,
        config: Arc::new(config),
        modes: Arc::new(AsyncMutex::new(HashMap::new())),
        watch: Arc::new(AsyncMutex::new(None)),
        provider: provider_cell,
        home_override: None,
        codemode: setup.codemode.clone(),
    })
}

pub async fn serve(
    addr: &str,
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
    auto: bool,
    allow_public_bind: bool,
) -> anyhow::Result<()> {
    // Parse address AND refuse non-loopback binds without `--allow-public-bind`.
    // See `webui_cmd::webui` for the same gate; documented at length there.
    let parsed: std::net::SocketAddr = addr
        .parse()
        .map_err(|e| anyhow::anyhow!("invalid address '{addr}': {e}"))?;
    if !parsed.ip().is_loopback() && !allow_public_bind {
        return Err(anyhow::anyhow!(
            "`dtcode serve` 默认仅绑定本地回环 (127.0.0.1)。绑定 {parsed} 会把 \
             带认证端点的 HTTP 服务暴露到路由可达的所有主机。加 \
             `--allow-public-bind` 标志确认。"
        ));
    }
    if !parsed.ip().is_loopback() {
        eprintln!(
            "\x1b[33m警告: serve 已绑定到 {parsed} —— 公开绑定,所有路由可达的主机都 \
             可访问。考虑: 启用 TLS / 反向代理 / 防火墙白名单。\x1b[0m"
        );
    }
    let addr = parsed.to_string();

    // serve 与 daemon 共用同一套运行态装配（RFC §D2：内嵌，不并行两套）。
    let state = assemble_serve_state(model_override, max_steps, yolo, auto).await?;

    // Build the HTTP app.
    let app = build_app(state);

    eprintln!("\x1b[1mDTCode Serve\x1b[0m — web frontend");
    eprintln!("监听中: http://{addr}");
    // 一次性 bootstrap 凭据：serve 的路由带 session 认证，不打印 token
    // 用户就会撞 401 墙且无解（webui/daemon --http 同范式；!160 前的
    // serve 是加认证前的老入口，auth 硬化时被遗漏）。
    let bootstrap = crate::webui::generate_token();
    let url = ["http://", &addr, "/?", "token", "=", &bootstrap].concat();
    eprintln!("  打开: \x1b[1;36m{url}\x1b[0m");
    if !parsed.ip().is_loopback() {
        eprintln!("  \x1b[33m!!! 已公开绑定 — 加防火墙/TLS !!!\x1b[0m");
    }
    eprintln!("按 Ctrl-C 停止。\n");

    // Start the server.
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(serve_shutdown_signal())
        .await?;

    // 优雅退出后强制刷一轮遥测（daemon 复用同一装配路径，同覆盖）。
    dtcloud_code_core::telemetry::flush();
    Ok(())
}

/// Build the Axum application.
///
/// API routes are mounted under a `require_session` middleware so every
/// `/api/*` call MUST present a valid `dtcode_webui` session cookie.
/// Previously these routes were unmounted from auth, which meant an
/// attacker who could reach the listener could POST `{"mode":"yolo"}`
/// after the bootstrap exchange and gain full yolo access — that was
/// the round-16 finding #1.
///
/// Asset routes (`/` and the catch-all) accept either a valid session
/// cookie OR an unconsumed one-time `?token` query parameter, so the
/// very first SPA load still works without a separate login dance.
pub fn build_app(state: AppState) -> axum::Router {
    build_app_with_auth(state, true)
}

/// daemon IPC 面变体：`/api/*` 不叠 session 鉴权（named pipe/UDS 的 DACL
/// 仅当前用户，M3 attach 客户端无凭据）；drain gate 保留（排空语义与
/// 面无关）。TCP 面必须走 [`build_app`]（loopback 可被本机任意进程连接）。
pub fn build_app_ipc(state: AppState) -> axum::Router {
    build_app_with_auth(state, false)
}

/// `require_auth = false` 仅限 daemon 的 IPC 面（D7：named pipe/UDS 的
/// DACL 即权限边界）；serve 与 daemon TCP 面恒为 true（round-16 finding
/// #1 的教训：/api/* 不能裸露在可被非本会话方连到的面上）。
fn build_app_with_auth(state: AppState, require_auth: bool) -> axum::Router {
    use axum::routing::{delete, get, post};

    // API router — every route is gated by the session middleware. We
    // mount the middleware on the router (not on each individual route)
    // so a future contributor adding a new `/api/...` route cannot
    // accidentally forget the auth gate.
    let api = axum::Router::new()
        .route("/api/health", get(health))
        .route("/api/subagents", get(subagents_handler))
        .route("/api/subagents/cancel", post(subagents_cancel_handler))
        .route("/api/chat", post(chat_handler))
        .route("/api/chat/stream", post(chat_stream_handler))
        .route("/api/chat/regenerate", post(chat_regenerate_handler))
        .route("/api/chat/cancel", post(cancel_handler))
        .route("/api/chat/clear", post(clear_history_handler))
        .route("/api/session/new", post(new_session_handler))
        .route("/api/session/branch", post(branch_session_handler))
        .route(
            "/api/session",
            delete(delete_session_handler).post(rename_session_handler),
        )
        .route("/api/chat/history", get(history_handler))
        .route("/api/chat/pending", get(pending_turn_handler))
        .route(
            "/api/checkpoint",
            get(list_checkpoints_handler).post(create_checkpoint_handler),
        )
        .route("/api/checkpoint/restore", post(restore_checkpoint_handler))
        .route(
            "/api/watch",
            get(watch_status_handler).post(watch_start_handler),
        )
        .route("/api/watch/off", post(watch_off_handler))
        .route("/api/chat/resume", post(resume_turn_handler))
        .route("/api/sessions", get(list_sessions_handler))
        .route("/api/tools", get(tools_handler))
        .route("/api/mode", get(get_mode_handler).post(post_mode_handler))
        .route("/api/modes", get(list_modes_handler))
        // 模型/Provider 管理（设置中心「模型」分区；与 desktop Tauri 命令同语义）
        .route(
            "/api/model/config",
            get(super::model_api::get_model_config_handler)
                .post(super::model_api::set_model_config_handler),
        )
        .route(
            "/api/model/switch",
            post(super::model_api::switch_model_handler),
        )
        .route("/api/admin/stats", get(admin_stats_handler))
        // 公众号激活（免费通道配额绑定）
        .route(
            "/api/gateway/qrcode",
            get(super::serve_panels::gateway_qrcode_handler),
        )
        .route(
            "/api/gateway/activation",
            get(super::serve_panels::gateway_activation_handler),
        )
        // WebUI sidebar panel endpoints
        .route("/api/files", get(files_handler))
        .route("/api/files/search", get(file_name_search_handler))
        .route("/api/search", get(super::serve_panels::search_line_handler))
        .route("/api/skills", get(skills_handler))
        .route("/api/agents", get(agents_handler))
        .route("/api/plugins", get(plugins_handler))
        .route("/api/git/info", get(super::serve_panels::git_info_handler))
        .route(
            "/api/git/status",
            get(super::serve_panels::git_status_handler),
        )
        .route("/api/git/diff", get(super::serve_panels::git_diff_handler))
        .route(
            "/api/git/stage",
            post(super::serve_panels::git_stage_handler),
        )
        .route(
            "/api/git/unstage",
            post(super::serve_panels::git_unstage_handler),
        )
        .route(
            "/api/git/discard",
            post(super::serve_panels::git_discard_handler),
        )
        .route(
            "/api/git/commit",
            post(super::serve_panels::git_commit_handler),
        )
        .route("/api/review", post(super::serve_panels::review_handler))
        .route(
            "/api/rules",
            get(super::serve_panels::rules_list_handler)
                .post(super::serve_panels::rule_create_handler),
        )
        .route(
            "/api/rules/save",
            post(super::serve_panels::rule_save_handler),
        )
        .route(
            "/api/rules/delete",
            post(super::serve_panels::rule_delete_handler),
        )
        .route(
            "/api/memories",
            get(super::serve_panels::memories_list_handler)
                .post(super::serve_panels::memory_set_handler),
        )
        .route(
            "/api/memories/delete",
            post(super::serve_panels::memory_delete_handler),
        );

    // M1b（RFC D6-2②）：daemon stop 排空期间拒绝新 turn。axum 的 layer
    // 顺序是「后加者在外先执行」，故 gate 在 require_session 内层：
    // 未认证请求先拿到 401，不向未认证方泄露 draining 状态；serve 直连
    // 路径没有 Extension，gate 直通。
    // M3：daemon IPC 面（require_auth=false）不叠 require_session——
    // pipe DACL 即权限边界，attach 客户端无凭据；drain gate 保留。
    let api = if require_auth {
        api.layer(axum::middleware::from_fn(
            crate::commands::daemon::reject_new_turns_when_draining,
        ))
        .layer(axum::middleware::from_fn(crate::webui::require_session))
    } else {
        api.layer(axum::middleware::from_fn(
            crate::commands::daemon::reject_new_turns_when_draining,
        ))
    };

    // Asset router — accepts EITHER a valid session cookie OR an
    // unconsumed `?token` query param. The webui_root
    // handler does its own bootstrap exchange, but assets may also
    // arrive with `?token` before any redirect (deep links, page
    // reloads). The middleware covers that case without forcing every
    // SPA route through webui_root.
    let assets = axum::Router::new()
        .route("/", get(crate::webui::webui_root))
        .fallback(get(crate::webui::webui_assets))
        .layer(axum::middleware::from_fn(
            crate::webui::require_session_or_bootstrap,
        ));

    axum::Router::new()
        .merge(api)
        .merge(assets)
        .with_state(state)
}

async fn health() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

/// POST /api/subagents/cancel：取消一个后台子代理（15.3b）。
/// 先试 inline（各会话注册表），未命中且 id 为 uuid 形态时落 15.2a 的
/// 取消标记文件（task-run 轮询后自行取消）。
async fn subagents_cancel_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    body: axum::Json<serde_json::Value>,
) -> axum::Json<serde_json::Value> {
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    if id.is_empty() {
        return axum::Json(serde_json::json!({ "cancelled": false, "reason": "missing id" }));
    }
    if state.manager.cancel_subagent(id).await {
        return axum::Json(serde_json::json!({ "cancelled": true }));
    }
    // cross-process：uuid 校验后写取消标记（路径拼自调用方输入）。
    if uuid::Uuid::parse_str(id).is_ok() {
        let marker = dtcloud_code_core::task_dispatcher::cancel_marker_path(id);
        if let Ok(marker) = marker {
            let written = tokio::task::spawn_blocking(move || {
                dtcloud_code_core::task_dispatcher::write_event_atomic(&marker, "cancelled")
            })
            .await
            .map(|res| res.is_ok())
            .unwrap_or(false);
            return axum::Json(serde_json::json!({ "cancelled": written }));
        }
    }
    axum::Json(serde_json::json!({ "cancelled": false, "reason": "unknown subagent" }))
}

/// GET /api/subagents：子代理运行态统一快照（15.3a）。
/// inline 后台（各会话注册表）+ cross-process（task_registry 全量）；
/// 鉴权与其他 /api/* 一致（session cookie / daemon IPC 面）。
async fn subagents_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::Json<serde_json::Value> {
    let snapshots = state.manager.subagent_snapshots().await;
    axum::Json(serde_json::json!({
        "subagents": snapshots,
        "total": snapshots.len(),
    }))
}

/// Admin health snapshot: live session counts, busy vs idle split, pool
/// capacity, plus this process's resource sample (D6-4「资源占用透明」——
/// 内存 / CPU 时间 / 线程数，取不到的指标为 null). Useful for ops dashboards
/// and CI smoke tests; not user-facing. Gated by the same session-cookie
/// middleware as the chat endpoints so unauthenticated probes can't enumerate
/// session counts.
async fn admin_stats_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::Json<serde_json::Value> {
    let stats = state.manager.stats().await;
    // 同步的系统调用（psapi / /proc）：放 spawn_blocking；join 失败就就地采一次。
    let process = tokio::task::spawn_blocking(dtcloud_code_core::process_stats::sample)
        .await
        .unwrap_or_else(|_| dtcloud_code_core::process_stats::sample());
    axum::Json(serde_json::json!({
        "sessions": {
            "total": stats.total_sessions,
            "busy": stats.busy_sessions,
            "idle": stats.idle_sessions,
            "max": stats.max_sessions,
        },
        "process": process,
    }))
}

/// List registered tools (for UI tooling/transparency).
async fn tools_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::Json<serde_json::Value> {
    let names: Vec<String> = state
        .registry
        .list()
        .iter()
        .map(|t| t.name().to_string())
        .collect();
    axum::Json(serde_json::json!({ "tools": names }))
}

/// Get current mode.
///
/// Unknown session ids (not in the SessionManager pool) return 404. The
/// webui relies on this to distinguish "session truly gone" (drop the
/// cached id and create a new one) from "server temporarily unreachable"
/// (keep the id and back off). New sessions created via
/// `POST /api/session/new` are pooled immediately, so their first
/// `GET /api/mode` returns 200 with the default "build" mode.
async fn get_mode_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    require_existing_agent(&state, &session_id).await?;
    let modes = state.modes.lock().await;
    let mode = modes
        .get(&session_id)
        .map(String::as_str)
        .unwrap_or("build");
    Ok(axum::Json(serde_json::json!({ "mode": mode })))
}

/// List available modes.
async fn list_modes_handler() -> axum::Json<serde_json::Value> {
    let presets = dtcloud_code_permission::ModePreset::all();
    let modes: Vec<serde_json::Value> = presets
        .iter()
        .map(|p| {
            serde_json::json!({
                "name": p.name,
                "label": p.label(),
                "sandbox": p.sandbox.as_str(),
            })
        })
        .collect();
    axum::Json(serde_json::json!({ "modes": modes }))
}

/// List project files for the WebUI file explorer sidebar panel.
async fn files_handler(
    _state: axum::extract::State<AppState>,
    axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let cwd = std::env::current_dir()
        .map_err(|error| internal_api_error("无法读取当前工作目录", error))?;
    let root_param = query.get("path").cloned();
    // read_dir/canonicalize/is_dir 都是同步 FS 系统调用，WebUI 并发请求下
    // 不能阻塞 axum worker（与 search_handler 同一模式）。
    let files =
        tokio::task::spawn_blocking(move || list_project_files(&cwd, root_param.as_deref()))
            .await
            .map_err(|error| internal_api_error("项目文件列表任务异常", error))?;
    Ok(axum::Json(serde_json::json!({ "files": files })))
}

fn list_project_files(cwd: &std::path::Path, root_param: Option<&str>) -> Vec<serde_json::Value> {
    let root = root_param
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| cwd.to_path_buf());
    let root = root
        .canonicalize()
        .ok()
        .filter(|path| path.starts_with(cwd))
        .unwrap_or_else(|| cwd.to_path_buf());
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        // Only surface the top-level entries; deep tree via recursive listing
        // would be too expensive for an HTTP endpoint.
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                // Skip hidden files/dirs and common build artifacts
                if name.starts_with('.') || name == "target" || name == "node_modules" {
                    continue;
                }
                let rel = path.strip_prefix(cwd).unwrap_or(&path);
                files.push(serde_json::json!({
                    "name": name,
                    "path": rel.display().to_string(),
                    "is_dir": path.is_dir(),
                }));
            }
        }
    }
    files.sort_by(|a, b| {
        let a_dir = a["is_dir"].as_bool().unwrap_or(false);
        let b_dir = b["is_dir"].as_bool().unwrap_or(false);
        b_dir.cmp(&a_dir).then_with(|| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .cmp(b["name"].as_str().unwrap_or(""))
        })
    });
    files
}

/// 按文件名/路径模糊搜索，供聊天输入框的 @/# 引用选择器使用。
async fn file_name_search_handler(
    _state: axum::extract::State<AppState>,
    axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let needle = query
        .get("q")
        .map(String::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if needle.is_empty() {
        return Ok(axum::Json(serde_json::json!({ "results": [] })));
    }
    let cwd = std::env::current_dir()
        .map_err(|error| internal_api_error("无法读取当前工作目录", error))?;
    let results = tokio::task::spawn_blocking(move || fuzzy_project_file_paths(&cwd, &needle))
        .await
        .map_err(|error| internal_api_error("项目文件搜索任务异常", error))?;
    Ok(axum::Json(serde_json::json!({ "results": results })))
}

fn fuzzy_project_file_paths(cwd: &std::path::Path, query: &str) -> Vec<String> {
    const MAX_RESULTS: usize = 50;
    let query = query.to_lowercase();
    // fs-scan-cache（omp 吸收）：清单来自目录 mtime 缓存，打字高峰不再
    // 每键全仓递归 read_dir；失效语义见 fs_cache.rs（mtime 指纹 + TTL 兜底）。
    let all_files = super::fs_cache::cached_project_file_paths(cwd);
    let mut scored = Vec::new();
    // 清单是共享快照：只对命中的 ≤50 条结果克隆路径，避免每次按键深拷贝
    // 全量文件列表（可达 20k 条）。
    for relative in all_files.iter() {
        if let Some(score) = fuzzy_path_score(relative, &query) {
            scored.push((score, relative));
        }
    }
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.len().cmp(&b.1.len()))
            .then_with(|| a.1.cmp(b.1))
    });
    scored
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, path)| path.clone())
        .collect()
}

/// `query` 必须是已小写的查询串。打分实现与 TUI 文件侧栏共用
/// [`crate::text_match::fuzzy_path_score`]（此前两处逐字节重复）。
fn fuzzy_path_score(path: &str, query: &str) -> Option<usize> {
    crate::text_match::fuzzy_path_score(path, query)
}

/// List loaded skills for the WebUI skills sidebar panel.
async fn skills_handler(
    _state: axum::extract::State<AppState>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let skills = tokio::task::spawn_blocking(list_skill_names)
        .await
        .map_err(|error| internal_api_error("技能列表任务异常", error))?;
    Ok(axum::Json(serde_json::json!({ "skills": skills })))
}

fn list_skill_names() -> Vec<serde_json::Value> {
    let mut skills = Vec::new();
    // Standard skill directories。HOME 无法解析时只保留 cwd 相对目录，
    // 不再回退 `./.dtcloud-code/skills` 冒充 home 下的目录。
    let mut dirs = Vec::new();
    if let Some(data_dir) = dtcloud_code_core::util::dtcloud_data_dir() {
        dirs.push(data_dir.join("skills").display().to_string());
    }
    dirs.push(".dtcloud-code/skills".to_string());
    for dir in dirs {
        let p = std::path::Path::new(&dir);
        if let Ok(entries) = std::fs::read_dir(p) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let skill_md = path.join("SKILL.md");
                    if skill_md.exists() {
                        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                            skills.push(serde_json::json!({
                                "name": name,
                                "builtin": false,
                            }));
                        }
                    }
                }
            }
        }
    }
    // 编译期嵌入的内置技能：此前只扫磁盘目录，内置技能在 WebUI 会话里不可见，
    // 模型只能靠 use_skill 的报错列表发现它们。裸名 = builtin: 前缀之后的部分
    // （/skill 与模型解析都接受裸名）。
    let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
    registry.load_builtin();
    for skill in registry.list() {
        let name = skill
            .name
            .strip_prefix("builtin:")
            .unwrap_or(&skill.name)
            .to_string();
        skills.push(serde_json::json!({
            "name": name,
            "description": skill.description,
            "builtin": true,
        }));
    }
    skills
}

/// List builtin roles + declared custom agents (`.dtcloud-code/agents/*.md`).
async fn agents_handler(
    _state: axum::extract::State<AppState>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let agents = tokio::task::spawn_blocking(list_agent_summaries)
        .await
        .map_err(|error| internal_api_error("代理列表任务异常", error))?;
    Ok(axum::Json(serde_json::json!({ "agents": agents })))
}

fn list_agent_summaries() -> Vec<serde_json::Value> {
    let mut agents: Vec<serde_json::Value> = dtcloud_code_core::agents::builtin_roles()
        .iter()
        .map(|(name, description)| {
            serde_json::json!({
                "name": name,
                "description": description,
                "source": "builtin",
            })
        })
        .collect();
    for decl in dtcloud_code_core::agents::load_all() {
        agents.push(serde_json::json!({
            "name": decl.name,
            "description": decl.description,
            "source": decl.source.as_str(),
            "model": decl.model,
            "tools": decl.tools,
        }));
    }
    agents
}

/// List configured MCP plugins.
async fn plugins_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::Json<serde_json::Value> {
    let plugins: Vec<serde_json::Value> = state
        .config
        .plugins
        .iter()
        .map(|p| {
            serde_json::json!({
                "name": p.name,
                "command": p.command,
            })
        })
        .collect();
    axum::Json(serde_json::json!({ "plugins": plugins }))
}

/// Switch mode.
async fn post_mode_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    let agent = require_existing_agent(&state, &session_id).await?;
    let mode_name = body.get("mode").and_then(|v| v.as_str()).unwrap_or("");
    match dtcloud_code_permission::parse_mode_command(mode_name) {
        Ok(Some(preset)) => {
            let mut agent = agent.lock().await;
            if let Some(gate) =
                super::build_permission_gate(&state.config, false, preset.approval, preset.sandbox)
            {
                agent.set_permission_gate(Some(gate));
            }
            agent.set_sandbox(super::build_sandbox(&state.config, preset.sandbox));
            agent.set_network_sandbox(super::build_network_sandbox(&state.config, preset.sandbox));
            // Batch 7.1 slice 3c: rebroadcast /mode hot-switch into codemode -
            // gate and host-side guard (sandbox + approval_lock) stay same-source
            // with the agent. Known limit: the codemode handle is shared across
            // serve sessions (one bridge table); with concurrent per-session mode
            // switches the last writer wins. Per-session isolation: 7.2.
            if let Some(handle) = &state.codemode {
                handle.set_gate(agent.permission_gate_arc());
                handle.set_nested_guard(agent.nested_guard_context());
            }
            // 评审 C2②：plan preset 补齐与桌面端本地路径对齐的另外两重保证
            // ——只读工具注册表（写面工具对模型隐藏，而非仅靠沙箱拒绝）与
            // 回复式计划提示词（core::plan 共享白名单/文案）；sandbox/approval
            // 已在上面设置。切回非 plan 时还原全量注册表与基础提示词
            // （幂等：叠加前先剥离既有后缀）。
            if preset.name == "plan" {
                agent.set_tool_registry(Arc::new(
                    dtcloud_code_core::plan::build_read_only_registry(&state.registry),
                ));
                let base = dtcloud_code_core::plan::strip_plan_reply_prompt(agent.system_prompt());
                let mut prompt = base.to_string();
                prompt.push_str("\n\n");
                prompt.push_str(dtcloud_code_core::plan::plan_reply_prompt());
                agent.set_system_prompt(prompt);
            } else {
                agent.set_tool_registry(Arc::clone(&state.registry));
                let restored =
                    dtcloud_code_core::plan::strip_plan_reply_prompt(agent.system_prompt())
                        .to_string();
                agent.set_system_prompt(restored);
            }
            state
                .modes
                .lock()
                .await
                .insert(session_id, preset.name.to_string());
            Ok(axum::Json(
                serde_json::json!({ "ok": true, "mode": preset.name, "label": preset.label() }),
            ))
        }
        Ok(None) => Ok(axum::Json(
            serde_json::json!({ "ok": false, "error": format!("未知模式: {mode_name}，可用: build, plan, auto, yolo") }),
        )),
        Err(e) => Ok(axum::Json(serde_json::json!({ "ok": false, "error": e }))),
    }
}

/// Chat handler: run the agent on the user's message and stream back the
/// final assistant text. We capture the agent's stderr-streamed text by
/// swapping in a capturing writer — but the simplest correct integration is
/// to run the agent and then read the last assistant message from the
/// session, which `Agent::run` leaves in place after each turn.
async fn chat_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    let agent = require_existing_agent(&state, &session_id).await?;
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    if message.trim().is_empty() {
        return Ok(axum::Json(
            serde_json::json!({ "reply": "", "error": "empty message" }),
        ));
    }
    let mut agent = agent.lock().await;
    let sid = agent.session_id().to_string();
    // 阶段 39：识别 message 里的图片路径，自动带 Attachment 走 vision 路径。
    let image_exts = ["png", "jpg", "jpeg", "gif", "webp"];
    let (clean_input, image_paths) = extract_image_paths_from(message, &image_exts);
    let text_input = if image_paths.is_empty() {
        message
    } else {
        clean_input.as_str()
    };
    let workspace = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let expanded_input =
        dtcloud_code_core::file_context::expand_file_references(text_input, &workspace);
    let result = if image_paths.is_empty() {
        agent.run(&expanded_input).await
    } else {
        let msg =
            dtcloud_code_core::message::Message::user_with_images(&expanded_input, image_paths);
        agent.push_user_message(msg);
        agent.run_with_attachments(&expanded_input).await
    };
    match result {
        Ok(()) => {
            let reply = agent
                .session()
                .messages()
                .iter()
                .rev()
                .find(|m| matches!(m.role, dtcloud_code_core::message::Role::Assistant))
                .map(|m| m.content.clone())
                .unwrap_or_default();
            let (prompt, completion) = (agent.token_usage().0, agent.token_usage().1);
            Ok(axum::Json(serde_json::json!({
                "reply": reply,
                "session_id": sid,
                "usage": { "prompt_tokens": prompt, "completion_tokens": completion }
            })))
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => Ok(axum::Json(
            serde_json::json!({ "reply": "", "error": "cancelled" }),
        )),
        Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => Ok(axum::Json(
            serde_json::json!({ "reply": "", "error": "max steps exceeded" }),
        )),
        Err(e) => Ok(axum::Json(
            serde_json::json!({ "reply": "", "error": format!("{e}") }),
        )),
    }
}

/// Chat history handler: return the current session's message history.
async fn history_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    require_existing_agent(&state, &session_id).await?;
    let persisted_id = session_id.clone();
    let stored = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::session_store::load_session_with_seq(&persisted_id)
    })
    .await
    .map_err(|error| {
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({ "error": error.to_string() })),
        )
    })?
    .map_err(|error| {
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({ "error": error.to_string() })),
        )
    })?;
    let messages: Vec<serde_json::Value> = stored
        .into_iter()
        .filter(|stored| {
            matches!(
                stored.message.role,
                dtcloud_code_core::message::Role::User
                    | dtcloud_code_core::message::Role::Assistant
            )
        })
        .map(|stored| {
            let message = stored.message;
            let branchable = message.role == dtcloud_code_core::message::Role::User
                || message.tool_calls.is_empty();
            serde_json::json!({
                "seq": stored.seq,
                "role": match &message.role {
                    dtcloud_code_core::message::Role::User => "user",
                    dtcloud_code_core::message::Role::Assistant => "assistant",
                    _ => "system",
                },
                "content": message.content,
                "branchable": branchable,
            })
        })
        .collect();
    Ok(axum::Json(
        serde_json::json!({ "session_id": session_id, "messages": messages }),
    ))
}

/// 清空当前 WebUI 会话的服务端上下文，与前端 `/clear` 同步生效。
async fn clear_history_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    let agent = require_existing_agent(&state, &session_id).await?;
    agent.lock().await.clear_session();
    Ok(axum::Json(serde_json::json!({ "ok": true })))
}

/// 合并持久会话元数据与 SessionManager 实时运行态，供 WebUI 会话侧栏使用。
async fn list_sessions_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let runtime = state.manager.runtime_sessions().await;
    let ids: Vec<String> = runtime.iter().map(|session| session.id.clone()).collect();
    prune_session_modes(&state.modes, &ids).await;
    let persisted = tokio::task::spawn_blocking(dtcloud_code_core::session_store::list_sessions)
        .await
        .map_err(|error| internal_api_error("会话列表任务异常", error))?
        .map_err(|error| internal_api_error("无法读取会话列表", error))?;
    let runtime_by_id: HashMap<_, _> = runtime
        .into_iter()
        .map(|session| (session.id.clone(), session))
        .collect();
    let mut sessions: Vec<serde_json::Value> = persisted
        .into_iter()
        .map(|session| {
            let runtime = runtime_by_id.get(&session.id);
            serde_json::json!({
                "id": session.id,
                "task_summary": if session.title.is_empty() { session.preview } else { session.title },
                "status": runtime.map(|item| item.status).unwrap_or("saved"),
                "model": if session.model.is_empty() { runtime.map(|item| item.model.as_str()).unwrap_or("") } else { session.model.as_str() },
                "updated_at": session.updated_at,
                "message_count": session.message_count,
                "turn_count": session.turn_count,
                "recovery_point": session.recovery_point,
            })
        })
        .collect();
    let persisted_ids: std::collections::HashSet<String> = sessions
        .iter()
        .filter_map(|session| session["id"].as_str().map(str::to_string))
        .collect();
    for (id, runtime) in runtime_by_id {
        if !persisted_ids.contains(&id) {
            sessions.insert(
                0,
                serde_json::json!({
                    "id": id,
                    "task_summary": "新会话",
                    "status": runtime.status,
                    "model": runtime.model,
                    "updated_at": "",
                    "message_count": 0,
                    "turn_count": 0,
                    "recovery_point": "尚未发送消息",
                }),
            );
        }
    }
    Ok(axum::Json(serde_json::json!({ "sessions": sessions })))
}

/// turn 级恢复查询：返回当前会话是否有未完成的 turn（中断/取消留下的
/// pending 标记）。WebUI 在载入会话时调用，用于展示"恢复"提示条。
async fn pending_turn_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    require_existing_agent(&state, &session_id).await?;
    let lookup_id = session_id.clone();
    let pending = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::session_store::pending_turn(&lookup_id)
    })
    .await
    .map_err(|error| {
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({ "error": error.to_string() })),
        )
    })?
    .map_err(|error| {
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({ "error": error.to_string() })),
        )
    })?;
    let pending = pending
        .map(|(input, started_at)| serde_json::json!({ "input": input, "started_at": started_at }));
    Ok(axum::Json(
        serde_json::json!({ "session_id": session_id, "pending": pending }),
    ))
}

/// turn 级恢复执行：注入与 REPL `/resume` 相同的持久化恢复提示消息，
/// 模型恢复后先检查现状再决定继续。pending 标记不在此清除——下一个
/// turn 正常完成时由 core 统一清除（与 REPL 行为一致）。
async fn resume_turn_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    let agent = require_existing_agent(&state, &session_id).await?;
    let lookup_id = session_id.clone();
    let pending = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::session_store::pending_turn(&lookup_id)
    })
    .await
    .map_err(|error| {
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({ "error": error.to_string() })),
        )
    })?
    .map_err(|error| {
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({ "error": error.to_string() })),
        )
    })?;
    let Some((input, started_at)) = pending else {
        return Ok(axum::Json(serde_json::json!({ "resumed": false })));
    };
    let mut agent = agent.lock().await;
    // 历史未载入时先拉取，保证注入消息落在真实会话末尾（与 REPL 一致）。
    if agent.session().messages().len() <= 1 {
        let _ = agent.restore_session();
    }
    let note = dtcloud_code_core::session_store::resume_note(&input, &started_at);
    agent.push_user_message(dtcloud_code_core::message::Message::user(&note));
    Ok(axum::Json(
        serde_json::json!({ "resumed": true, "note": note }),
    ))
}

/// checkpoint（任务级恢复点）serve 侧接线：核心逻辑在 core::checkpoint
/// （git tag + 元数据），这里只做 HTTP 适配；git 子进程与 jsonl 读写
/// 全部放 spawn_blocking。restore 是破坏性操作（git reset --hard），
/// 要求 body 显式携带 `confirm: true`，并受会话 cookie 中间件保护。
async fn create_checkpoint_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let session_id = require_session_id(&headers)?;
    let _agent = require_existing_agent(&state, &session_id).await?;
    let summary = body
        .get("summary")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let cwd = std::env::current_dir()
        .map_err(|error| internal_api_error("无法读取当前工作目录", error))?;
    let entry = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::checkpoint::create_checkpoint(&cwd, &summary)
    })
    .await
    .map_err(|error| internal_api_error("恢复点创建任务异常", error))?
    .map_err(|error| {
        (
            axum::http::StatusCode::CONFLICT,
            axum::Json(serde_json::json!({ "error": error })),
        )
    })?;
    Ok(axum::Json(serde_json::json!({
        "checkpoint": {
            "id": entry.id,
            "ts": entry.ts,
            "cwd": entry.cwd,
            "head": entry.head,
            "summary": entry.summary,
        }
    })))
}

async fn list_checkpoints_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let session_id = require_session_id(&headers)?;
    let _agent = require_existing_agent(&state, &session_id).await?;
    let cwd = std::env::current_dir()
        .map_err(|error| internal_api_error("无法读取当前工作目录", error))?;
    let entries =
        tokio::task::spawn_blocking(move || dtcloud_code_core::checkpoint::list_checkpoints(&cwd))
            .await
            .map_err(|error| internal_api_error("恢复点列表任务异常", error))?;
    let checkpoints: Vec<serde_json::Value> = entries
        .into_iter()
        .map(|entry| {
            serde_json::json!({
                "id": entry.id,
                "ts": entry.ts,
                "cwd": entry.cwd,
                "head": entry.head,
                "summary": entry.summary,
            })
        })
        .collect();
    Ok(axum::Json(
        serde_json::json!({ "checkpoints": checkpoints }),
    ))
}

async fn restore_checkpoint_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let session_id = require_session_id(&headers)?;
    let _agent = require_existing_agent(&state, &session_id).await?;
    let id = body
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if id.is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "missing checkpoint id" })),
        ));
    }
    // 破坏性操作（丢弃恢复点之后的所有提交）要求显式确认。
    if body.get("confirm").and_then(|v| v.as_bool()) != Some(true) {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(
                serde_json::json!({ "error": "restore requires confirm: true (discards commits after the checkpoint)" }),
            ),
        ));
    }
    let cwd = std::env::current_dir()
        .map_err(|error| internal_api_error("无法读取当前工作目录", error))?;
    let entry = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::checkpoint::restore_checkpoint(&cwd, &id)
    })
    .await
    .map_err(|error| internal_api_error("恢复点回滚任务异常", error))?
    .map_err(|error| {
        (
            axum::http::StatusCode::CONFLICT,
            axum::Json(serde_json::json!({ "error": error })),
        )
    })?;
    Ok(axum::Json(serde_json::json!({
        "restored": true,
        "checkpoint": {
            "id": entry.id,
            "ts": entry.ts,
            "cwd": entry.cwd,
            "head": entry.head,
            "summary": entry.summary,
        }
    })))
}

/// `/watch` serve 侧接线（核心循环在 core::watch）：启动后文件变更自动
/// 执行命令，执行记录聚合在 AppState 供 WebUI 轮询。
async fn watch_start_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let session_id = require_session_id(&headers)?;
    let _agent = require_existing_agent(&state, &session_id).await?;
    let command = body
        .get("command")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if command.is_empty() {
        return Err((
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "missing command" })),
        ));
    }
    let cwd = std::env::current_dir()
        .map_err(|error| internal_api_error("无法读取当前工作目录", error))?;
    let (handle, mut rx) =
        dtcloud_code_core::watch::spawn_watch(cwd, command.clone()).map_err(|error| {
            (
                axum::http::StatusCode::CONFLICT,
                axum::Json(serde_json::json!({ "error": error })),
            )
        })?;

    let mut watch = state.watch.lock().await;
    // 已有运行中的 watch：先停旧的再启动新的（serve 场景无交互终端，
    // 直接替换并在响应中告知）。
    let replaced = watch.is_some();
    if let Some(old) = watch.as_ref() {
        old.handle.stop();
    }
    // 聚合任务：把执行记录追加进共享环形缓冲（保留最近 20 条）。
    let runs: Arc<AsyncMutex<Vec<dtcloud_code_core::watch::WatchRun>>> =
        Arc::new(AsyncMutex::new(Vec::new()));
    let sink = Arc::clone(&runs);
    tokio::spawn(async move {
        while let Some(run) = rx.recv().await {
            let mut buf = sink.lock().await;
            if buf.len() >= 20 {
                buf.remove(0);
            }
            buf.push(run);
        }
    });
    *watch = Some(ActiveWatch {
        handle,
        command: command.clone(),
        runs,
    });
    Ok(axum::Json(serde_json::json!({
        "active": true,
        "command": command,
        "replaced": replaced,
    })))
}

/// 当前 watch 状态：是否活跃、命令、最近执行记录。
async fn watch_status_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let watch = state.watch.lock().await;
    match watch.as_ref() {
        None => Ok(axum::Json(
            serde_json::json!({ "active": false, "command": "", "runs": [] }),
        )),
        Some(active) => {
            let runs = active.runs.lock().await;
            Ok(axum::Json(serde_json::json!({
                "active": !active.handle.is_stopped(),
                "command": active.command,
                "runs": *runs,
            })))
        }
    }
}

/// 停止 watch（幂等）。
async fn watch_off_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let session_id = require_session_id(&headers)?;
    let _agent = require_existing_agent(&state, &session_id).await?;
    let mut watch = state.watch.lock().await;
    let stopped = watch.is_some();
    if let Some(active) = watch.as_ref() {
        active.handle.stop();
    }
    *watch = None;
    Ok(axum::Json(
        serde_json::json!({ "active": false, "stopped": stopped }),
    ))
}

/// SSE streaming chat handler. Returns `text/event-stream` with agent events.
/// axum 0.8：`Sse::keep_alive` 返回 `Sse<KeepAliveStream<_>>` 包装类型，
/// 统一以 `Response` 返回（`.into_response()`），签名不再钉死内部流类型。
async fn chat_stream_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> Result<axum::response::Response, (axum::http::StatusCode, axum::Json<serde_json::Value>)> {
    let message = body
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let session_id = require_session_id(&headers)?;
    let agent = require_existing_agent(&state, &session_id).await?;
    if message.trim().is_empty() {
        return Ok(sse_error_response("empty message"));
    }
    Ok(start_turn_stream(
        agent,
        session_id,
        StreamTurnAction::Send(message),
    ))
}

/// 就地重新生成最后一轮（P2）：回滚到最后一条 user 消息后重跑，不新增
/// user 行。与 `/api/chat/stream` 共用同一 SSE 管线与 `set_turn` 重入语义。
async fn chat_regenerate_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::response::Response, ApiError> {
    let session_id = require_session_id(&headers)?;
    let agent = require_existing_agent(&state, &session_id).await?;
    Ok(start_turn_stream(
        agent,
        session_id,
        StreamTurnAction::Regenerate,
    ))
}

/// 单条 error 事件的 SSE 响应（请求校验失败等未进入 turn 的场景）。
fn sse_error_response(message: &str) -> axum::response::Response {
    use axum::response::IntoResponse;
    let stream: std::pin::Pin<
        Box<
            dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>
                + Send,
        >,
    > = Box::pin(futures::stream::iter(vec![Ok(
        axum::response::sse::Event::default()
            .event("error")
            .data(message),
    )]));
    axum::response::Sse::new(stream).into_response()
}

/// 流式 turn 的启动动作：正常发送 vs 就地重新生成。
enum StreamTurnAction {
    Send(String),
    Regenerate,
}

/// 建立 turn 事件管线（agent → hub → SSE）并启动 turn 任务，返回 SSE 响应。
///
/// 同一会话重入时 `set_turn` 会中止上一轮（既有语义），新旧连接互不影响
/// 其他会话。
fn start_turn_stream(
    agent: ManagedAgent,
    session_id: String,
    action: StreamTurnAction,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    use futures::StreamExt;

    // Agent 侧 chunk sender 类型由 core 固定为 unbounded；M1b（RFC §3.1）
    // 在 agent 与 SSE 响应之间插入广播 hub：agent → pumper → hub（broadcast
    // 扇出）→ 本连接的订阅端 → 有界转发。慢客户端策略不变：有界通道满
    // （或订阅端落后环形缓冲）即投递显式截断通知后断连，agent 后续 emit
    // 因无接收端成为 no-op，内存不再随慢客户端无界增长。
    let (agent_tx, agent_rx) =
        tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();
    let hub = super::turn_hub::TurnHub::new();
    let hub_rx = hub.subscribe();
    // pump 消费 hub：此后 broadcast sender 只活在 pumper 里，turn 结束时
    // 订阅端随 pumper 退出看到 Closed（与单发送端时代 drop sender 即关流
    // 的语义等价）。
    hub.pump_from(agent_rx);
    let (sse_tx, sse_rx) =
        tokio::sync::mpsc::channel::<dtcloud_code_core::agent::StreamEvent>(SSE_CHANNEL_CAPACITY);
    spawn_sse_forwarder(hub_rx, sse_tx, session_id.clone());
    let sid = session_id.clone();
    let is_regenerate = matches!(action, StreamTurnAction::Regenerate);
    // 保留一个发送端副本：重新生成可能在进入 turn 循环前失败（无 user 行、
    // 回滚 I/O 失败），core 不会自发 Error 事件；补一条，避免客户端只看到
    // 流关闭而拿不到原因。
    let error_tx = agent_tx.clone();
    let handle = tokio::spawn(async move {
        let mut agent = agent.lock().await;
        // 立即释放上一条流的发送端，避免同一会话重入时旧 SSE 连接
        // 一直等到新一轮结束才关闭。
        drop(agent.swap_chunk_sender(Some(agent_tx)));
        let result = match action {
            StreamTurnAction::Send(message) => {
                // 阶段 39：识别 message 里的图片路径，自动带 Attachment 走 vision 路径。
                let image_exts = ["png", "jpg", "jpeg", "gif", "webp"];
                let (clean_input, image_paths) = extract_image_paths_from(&message, &image_exts);
                let text_input = if image_paths.is_empty() {
                    message.as_str()
                } else {
                    clean_input.as_str()
                };
                let workspace =
                    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
                let expanded_input =
                    dtcloud_code_core::file_context::expand_file_references(text_input, &workspace);
                if image_paths.is_empty() {
                    agent.run(&expanded_input).await
                } else {
                    let msg = dtcloud_code_core::message::Message::user_with_images(
                        &expanded_input,
                        image_paths,
                    );
                    agent.push_user_message(msg);
                    agent.run_with_attachments(&expanded_input).await
                }
            }
            StreamTurnAction::Regenerate => agent.regenerate_last_turn().await,
        };
        agent.swap_chunk_sender(None);
        if let Err(e) = &result {
            if is_regenerate {
                let _ = error_tx.send(dtcloud_code_core::agent::StreamEvent::Error(format!("{e}")));
            }
            eprintln!("\x1b[31mSSE agent error:\x1b[0m {e}");
        }
        crate::webui::clear_turn(&sid);
    });
    crate::webui::set_turn(&session_id, handle);

    let stream: std::pin::Pin<
        Box<
            dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>
                + Send,
        >,
    > = Box::pin(
        tokio_stream::wrappers::ReceiverStream::new(sse_rx).map(|event| {
            let (event_type, data) = stream_event_to_sse(event);
            Ok(axum::response::sse::Event::default()
                .event(event_type)
                .data(data))
        }),
    );
    axum::response::Sse::new(stream)
        .keep_alive(axum::response::sse::KeepAlive::default())
        .into_response()
}

/// SSE 每客户端有界缓冲容量（事件条数）。TextDelta 粒度的 1024 条对正常
/// 客户端足够；超出即视为慢客户端并断连。
const SSE_CHANNEL_CAPACITY: usize = 1024;

/// 慢客户端截断通知的最长投递等待。通道已满时普通 send 会被绕过，
/// 截断事件用 `send().await` 等容量——客户端还活着（只是慢）就能送达；
/// 超时说明客户端已死，放弃并退出。
const SSE_TRUNCATION_NOTICE_TIMEOUT_SECS: u64 = 2;

/// 把 hub 的广播流转发进有界 SSE 通道（每客户端一个订阅端）。
///
/// 策略：有界通道满（慢客户端）时记录 warn，尽力投递一条显式
/// `Error("stream truncated: ...")` 再退出任务——否则客户端无法区分
/// "正常结束"与"被截断"。`sse_tx` 随任务释放，SSE body 结束，客户端
/// 断连重连；订阅端同时被丢弃。订阅端整体落后超过 hub 环形缓冲
/// （`Lagged`）视同同一截断路径；其他订阅端不受影响——多端扇出与
/// 慢客户端隔离的回归见 `broadcast_fans_out_to_all_subscribers` /
/// `stalled_subscriber_does_not_starve_healthy_one`（turn_hub.rs）与
/// 本文件 `sse_pipeline_keeps_serve_semantics` 系列。
fn spawn_sse_forwarder(
    mut hub_rx: tokio::sync::broadcast::Receiver<dtcloud_code_core::agent::StreamEvent>,
    sse_tx: tokio::sync::mpsc::Sender<dtcloud_code_core::agent::StreamEvent>,
    session_id: String,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let event = match hub_rx.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(
                        session_id = %session_id,
                        skipped,
                        "SSE subscriber lagged behind turn hub; closing stream"
                    );
                    let notice = dtcloud_code_core::agent::StreamEvent::Error(format!(
                        "stream truncated: {skipped} events skipped (client too slow)"
                    ));
                    if tokio::time::timeout(
                        std::time::Duration::from_secs(SSE_TRUNCATION_NOTICE_TIMEOUT_SECS),
                        sse_tx.send(notice),
                    )
                    .await
                    .is_err()
                    {
                        tracing::warn!(
                            session_id = %session_id,
                            "截断事件投递超时（客户端已停止读取），放弃"
                        );
                    }
                    break;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            };
            match sse_tx.try_send(event) {
                Ok(()) => {}
                Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                    tracing::warn!(
                        session_id = %session_id,
                        capacity = SSE_CHANNEL_CAPACITY,
                        "SSE client too slow; closing stream"
                    );
                    let notice = dtcloud_code_core::agent::StreamEvent::Error(
                        "stream truncated: client too slow".into(),
                    );
                    if tokio::time::timeout(
                        std::time::Duration::from_secs(SSE_TRUNCATION_NOTICE_TIMEOUT_SECS),
                        sse_tx.send(notice),
                    )
                    .await
                    .is_err()
                    {
                        tracing::warn!(
                            session_id = %session_id,
                            "截断事件投递超时（客户端已停止读取），放弃"
                        );
                    }
                    break;
                }
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => break,
            }
        }
    })
}

/// Cancel the currently-running agent turn, if any.
async fn cancel_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    let agent = require_existing_agent(&state, &session_id).await?;
    crate::webui::abort_turn(&session_id);
    // abort 会跳过流任务尾部的常规清理。显式移除 Agent 持有的发送端，
    // 让 HTTP SSE body 在取消后及时结束，而不是保持到下一轮对话。
    agent.lock().await.swap_chunk_sender(None);
    Ok(axum::Json(serde_json::json!({ "status": "cancelled" })))
}

/// Convert a `StreamEvent` to an SSE (event_type, data) pair.
///
/// Pure function — no I/O, no HTTP dependencies — making it easy to
/// unit-test the exact wire format that Web UI clients receive.
/// Takes ownership: text/reasoning deltas are the hot path (one per streamed
/// token), so moving their payload out beats cloning it per event.
pub fn stream_event_to_sse(event: dtcloud_code_core::agent::StreamEvent) -> (&'static str, String) {
    use dtcloud_code_core::agent::StreamEvent as E;
    match event {
        E::TextDelta(delta) => ("text", delta),
        E::ReasoningDelta(delta) => ("reasoning", delta),
        E::ToolCall {
            name,
            id,
            arguments,
        } => (
            "tool_call",
            serde_json::json!({"name": name, "id": id, "arguments": arguments}).to_string(),
        ),
        E::ToolResult {
            name,
            id,
            result,
            success,
        } => (
            "tool_result",
            serde_json::json!({"name": name, "id": id, "result": result, "success": success})
                .to_string(),
        ),
        E::TurnSummary(summary) => (
            "turn_summary",
            serde_json::to_string(&summary).unwrap_or_else(|_| "{}".to_string()),
        ),
        E::Done => ("done", String::new()),
        E::Error(e) => ("error", e),
        // 阶段 45：降级事件——SSE 透传给 WebUI，让前端展示"换了模型 + 为什么换"
        E::Failover { from, to, reason } => (
            "failover",
            serde_json::json!({"from": from, "to": to, "reason": reason}).to_string(),
        ),
        // 阶段 46：路由事件——SSE 透传给 WebUI，让前端展示"任务被路由到了哪个模型"
        E::Routed { to, tier, gate } => (
            "routed",
            serde_json::json!({"to": to, "tier": tier, "gate": gate}).to_string(),
        ),
        // 协调器阶段标记（headless run --output-format 消费；WebUI switch
        // 对未知类型静默忽略，SSE 透传即可）。
        E::Phase { phase } => ("phase", phase),
    }
}

/// 阶段 39：从 message 文本里提取图片文件路径（与 repl.rs 的 extract_image_paths 同逻辑）。
///
/// 扫描空白分隔 token，若是存在的本地文件且扩展名匹配图片格式，剔除并收集。
/// WebUI 用户在消息里粘贴图片路径时（如 "描述这张图 /tmp/x.png"），自动带
/// Attachment 走 vision 路径。
fn extract_image_paths_from(input: &str, exts: &[&str]) -> (String, Vec<String>) {
    let mut image_paths = Vec::new();
    let mut remaining: Vec<&str> = Vec::new();
    for token in input.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        let is_image = exts.iter().any(|e| lower.ends_with(&format!(".{e}")))
            && std::path::Path::new(token).exists();
        if is_image {
            image_paths.push(token.to_string());
        } else {
            remaining.push(token);
        }
    }
    (remaining.join(" "), image_paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::agent::StreamEvent;

    fn sse(event: StreamEvent) -> (String, String) {
        let (ty, data) = stream_event_to_sse(event);
        (ty.to_string(), data)
    }

    #[test]
    fn text_delta() {
        let e = StreamEvent::TextDelta("hello".into());
        assert_eq!(sse(e), ("text".to_string(), "hello".to_string()));
    }

    #[test]
    fn text_delta_empty() {
        let e = StreamEvent::TextDelta(String::new());
        assert_eq!(sse(e), ("text".to_string(), String::new()));
    }

    #[test]
    fn reasoning_delta() {
        let e = StreamEvent::ReasoningDelta("thinking...".into());
        assert_eq!(sse(e), ("reasoning".to_string(), "thinking...".to_string()));
    }

    #[test]
    fn tool_call_serializes_json() {
        let e = StreamEvent::ToolCall {
            name: "bash".into(),
            id: "tc1".into(),
            arguments: r#"{"cmd":"ls"}"#.into(),
        };
        let (ty, data) = sse(e);
        assert_eq!(ty, "tool_call");
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(v["name"], "bash");
        assert_eq!(v["id"], "tc1");
        assert_eq!(v["arguments"], r#"{"cmd":"ls"}"#);
    }

    #[test]
    fn tool_result_serializes_json() {
        let e = StreamEvent::ToolResult {
            name: "read_file".into(),
            id: "tr1".into(),
            result: "file content".into(),
            success: true,
        };
        let (ty, data) = sse(e);
        assert_eq!(ty, "tool_result");
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(v["name"], "read_file");
        assert_eq!(v["id"], "tr1");
        assert_eq!(v["result"], "file content");
        assert_eq!(v["success"], true);
    }

    #[test]
    fn tool_result_failure() {
        let e = StreamEvent::ToolResult {
            name: "bash".into(),
            id: "tr2".into(),
            result: "command not found".into(),
            success: false,
        };
        let (_ty, data) = sse(e);
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(v["success"], false);
    }

    #[test]
    fn turn_summary_serializes_json() {
        let e = StreamEvent::TurnSummary(dtcloud_code_core::agent::TurnSummary {
            duration_ms: 1_200,
            rounds: 2,
            tool_calls: 1,
            prompt_tokens: 800,
            completion_tokens: 200,
            cached_tokens: 400,
            files_changed: vec!["src/agent.rs".into()],
            commands: vec![dtcloud_code_core::agent::TurnCommand {
                command: "cargo test -p core".into(),
                success: true,
                is_test: true,
            }],
        });
        let (ty, data) = sse(e);
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(ty, "turn_summary");
        assert_eq!(v["files_changed"][0], "src/agent.rs");
        assert_eq!(v["commands"][0]["is_test"], true);
        assert_eq!(v["prompt_tokens"], 800);
    }

    #[test]
    fn done_event() {
        let e = StreamEvent::Done;
        assert_eq!(sse(e), ("done".to_string(), String::new()));
    }

    #[test]
    fn error_event() {
        let e = StreamEvent::Error("something went wrong".into());
        assert_eq!(
            sse(e),
            ("error".to_string(), "something went wrong".to_string())
        );
    }

    #[test]
    fn error_empty_string() {
        let e = StreamEvent::Error(String::new());
        assert_eq!(sse(e), ("error".to_string(), String::new()));
    }

    #[test]
    fn tool_call_empty_fields() {
        let e = StreamEvent::ToolCall {
            name: String::new(),
            id: String::new(),
            arguments: String::new(),
        };
        let (ty, data) = sse(e);
        assert_eq!(ty, "tool_call");
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(v["name"], "");
        assert_eq!(v["arguments"], "");
    }

    #[test]
    fn require_session_id_present_and_missing() {
        let mut h = axum::http::HeaderMap::new();
        let err = require_session_id(&h).expect_err("missing header must error");
        assert_eq!(err.0, axum::http::StatusCode::BAD_REQUEST);
        h.insert("x-session-id", "abc".parse().unwrap());
        assert_eq!(require_session_id(&h).unwrap(), "abc");
        // whitespace-only is treated as missing
        let mut h2 = axum::http::HeaderMap::new();
        h2.insert("x-session-id", "  ".parse().unwrap());
        let err = require_session_id(&h2).expect_err("whitespace header must error");
        assert_eq!(err.0, axum::http::StatusCode::BAD_REQUEST);
    }

    #[test]
    fn file_name_search_supports_subsequence_and_ranks_basename_first() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("src/nested")).unwrap();
        std::fs::write(temp.path().join("src/file_context.rs"), "").unwrap();
        std::fs::write(temp.path().join("src/nested/fancy_component.rs"), "").unwrap();
        std::fs::write(temp.path().join("src/unrelated.rs"), "").unwrap();

        let results = fuzzy_project_file_paths(temp.path(), "fctx");

        assert_eq!(results, vec!["src/file_context.rs"]);
        assert_eq!(fuzzy_path_score("src/main.rs", "main"), Some(4));
        // 大小写不敏感：ASCII 路径走无分配快路径，得分与全小写路径一致。
        assert_eq!(fuzzy_path_score("src/Main.RS", "main"), Some(4));
        assert_eq!(fuzzy_path_score("src/Main.RS", "smr"), Some(207));
        // 非 ASCII 路径保留整体转小写的回退语义。
        assert_eq!(
            fuzzy_path_score("文档/Src/Main.RS", "main"),
            fuzzy_path_score("文档/src/main.rs", "main")
        );
    }

    #[tokio::test]
    async fn prune_session_modes_removes_stale_entries() {
        let modes = AsyncMutex::new(HashMap::new());
        {
            let mut guard = modes.lock().await;
            guard.insert("live-1".into(), "build".into());
            guard.insert("stale-1".into(), "plan".into());
        }

        prune_session_modes(&modes, &["live-1".to_string()]).await;

        let guard = modes.lock().await;
        assert_eq!(guard.len(), 1);
        assert_eq!(guard.get("live-1").map(String::as_str), Some("build"));
    }

    /// Bug C1 regression: `ServeAgentFactory::build` must attach the shared
    /// `quota_log` so `Chunk::Usage` events from each session's agent are
    /// appended to `~/.dtcloud-code/usage.jsonl`. Before the fix the factory
    /// skipped `with_quota_log`, so serve-side traffic was silently lost and
    /// `check_quota` saw zero usage.
    ///
    /// `Agent::quota_log()` exposes the attached handle, so a non-`None`
    /// result is sufficient evidence the wiring is in place.
    #[test]
    fn serve_factory_attaches_quota_log() {
        use dtcloud_code_core::agent::Agent;
        use dtcloud_code_core::provider::MockProvider;
        use dtcloud_code_core::quota_log::UsageLog;
        use dtcloud_code_core::session_manager::AgentFactory;
        use dtcloud_code_core::tool::Registry;

        let provider: Arc<dyn dtcloud_code_core::provider::Provider> =
            Arc::new(MockProvider::new("mock", "mock-model"));
        let registry = Arc::new(Registry::new());
        let config = Arc::new(dtcloud_code_config::Config::default());
        let quota_log = Arc::new(UsageLog::open(std::path::PathBuf::from("/dev/null")));
        let factory = ServeAgentFactory {
            provider: Arc::new(std::sync::RwLock::new(provider)),
            registry,
            config,
            system_prompt: String::new(),
            yolo: true,
            max_steps: 1,
            max_subagent_depth: 0,
            context_window: 0,
            auto_mode: false,
            quota_log: Arc::clone(&quota_log),
            schema_log: crate::commands::schema_metrics_log(),
            capability_candidates: Vec::new(),
            capability_log: None,
            mcp_disclosure: None,
            codemode: None,
        };
        let agent: Agent = factory.build("test-session").expect("build");
        // The agent must carry the same `quota_log` Arc we constructed (not a
        // fresh, independent one). `quota_log()` returns the Option<&Arc>,
        // so pointer-style Arc::ptr_eq is the right equality check.
        let attached = agent
            .quota_log()
            .expect("ServeAgentFactory::build must attach quota_log");
        assert!(
            Arc::ptr_eq(attached, &quota_log),
            "factory must share the same Arc<UsageLog> handle"
        );
    }

    /// 组装完整 M1b 管线：agent unbounded → hub pumper → 订阅端 → 有界 SSE
    /// 通道。返回 (agent 发送端, 转发任务句柄, SSE 接收端)。
    fn spawn_sse_pipeline(
        capacity: usize,
    ) -> (
        tokio::sync::mpsc::UnboundedSender<StreamEvent>,
        tokio::task::JoinHandle<()>,
        tokio::sync::mpsc::Receiver<StreamEvent>,
    ) {
        let (agent_tx, agent_rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();
        let hub = crate::commands::turn_hub::TurnHub::new();
        let hub_sub = hub.subscribe();
        hub.pump_from(agent_rx);
        let (sse_tx, sse_rx) = tokio::sync::mpsc::channel::<StreamEvent>(capacity);
        let handle = spawn_sse_forwarder(hub_sub, sse_tx, "test-session".into());
        (agent_tx, handle, sse_rx)
    }

    /// Slow-client policy: once the bounded SSE channel is full, the
    /// forwarder delivers an explicit truncation notice (`Error`), exits,
    /// and drops its hub subscription so this client stops receiving —
    /// while the agent-side pipeline stays alive for other subscribers.
    #[tokio::test]
    async fn sse_forwarder_disconnects_slow_client() {
        let (agent_tx, handle, mut sse_rx) = spawn_sse_pipeline(2);

        // Flood without draining: the forwarder must give up after the
        // bounded channel fills, not buffer everything upstream.
        for _ in 0..100 {
            if agent_tx.send(StreamEvent::TextDelta("x".into())).is_err() {
                break;
            }
        }

        // Drain slowly (a slow-but-alive client): the truncation notice must
        // arrive after the buffered backlog, before the stream ends.
        let mut saw_notice = false;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while let Ok(Some(event)) =
            tokio::time::timeout(std::time::Duration::from_millis(200), sse_rx.recv()).await
        {
            if matches!(&event, StreamEvent::Error(msg) if msg.contains("truncated")) {
                saw_notice = true;
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "truncation notice must arrive within the notice timeout"
            );
        }
        assert!(
            saw_notice,
            "slow client must see an explicit truncation error"
        );

        tokio::time::timeout(std::time::Duration::from_secs(5), handle)
            .await
            .expect("forwarder must exit once the bounded channel is full")
            .unwrap();
        // 截断后本客户端的流必须已终止：后续事件不再投递（sse_tx 随转发器
        // 退出而释放），agent 侧管线继续存活、不影响其他订阅端。
        agent_tx.send(StreamEvent::Done).unwrap();
        assert!(
            sse_rx.recv().await.is_none(),
            "truncated client's stream must have ended"
        );
    }

    /// Healthy path: events below capacity are all forwarded, and dropping
    /// the agent sender ends the SSE stream cleanly（pumper 退出 → hub 最后
    /// 一个 sender 释放 → 订阅端 Closed → 流结束，与单发送端时代语义一致）。
    #[tokio::test]
    async fn sse_forwarder_forwards_and_ends_on_close() {
        let (agent_tx, handle, mut sse_rx) = spawn_sse_pipeline(8);

        for i in 0..3 {
            agent_tx
                .send(StreamEvent::TextDelta(format!("chunk-{i}")))
                .unwrap();
        }
        agent_tx.send(StreamEvent::Done).unwrap();
        drop(agent_tx);

        let mut received = Vec::new();
        while let Some(ev) = sse_rx.recv().await {
            received.push(ev);
        }
        assert_eq!(received.len(), 4, "all events must pass through in order");
        handle.await.unwrap();
    }

    /// M1b 回归（RFC §6.2 标注的最大风险点）：同一 turn 的两个 SSE 客户端
    /// 各自完整收到同一事件序列。单发送端时代只有一个消费者能拿到事件——
    /// 多端同时观察同一 turn 是本次广播改造的核心行为前提。
    #[tokio::test]
    async fn two_sse_clients_observe_same_turn() {
        let hub = crate::commands::turn_hub::TurnHub::new();

        let mut streams = Vec::new();
        for _ in 0..2 {
            streams.push(hub.subscribe());
        }
        let (agent_tx, agent_rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();
        hub.pump_from(agent_rx);

        for i in 0..6 {
            agent_tx
                .send(StreamEvent::TextDelta(format!("chunk-{i}")))
                .unwrap();
        }
        agent_tx.send(StreamEvent::Done).unwrap();
        drop(agent_tx);

        for (idx, rx) in streams.iter_mut().enumerate() {
            let mut seen = Vec::new();
            while let Ok(event) = rx.recv().await {
                seen.push(event);
            }
            assert_eq!(seen.len(), 7, "client {idx} must see every event");
            assert!(matches!(seen.last(), Some(StreamEvent::Done)));
            assert!(matches!(&seen[0], StreamEvent::TextDelta(t) if t == "chunk-0"));
        }
    }

    /// M1b 回归：一个慢客户端被截断，不得影响同一 turn 的健康客户端。
    #[tokio::test]
    async fn slow_client_truncation_does_not_affect_others() {
        let hub = crate::commands::turn_hub::TurnHub::new();

        let (slow_tx, mut slow_rx) = tokio::sync::mpsc::channel::<StreamEvent>(2);
        let slow_sub = hub.subscribe();
        let (fast_tx, mut fast_rx) = tokio::sync::mpsc::channel::<StreamEvent>(64);
        let fast_sub = hub.subscribe();
        let (agent_tx, agent_rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();
        hub.pump_from(agent_rx);
        spawn_sse_forwarder(slow_sub, slow_tx, "slow".into());
        spawn_sse_forwarder(fast_sub, fast_tx, "fast".into());

        for i in 0..24 {
            agent_tx
                .send(StreamEvent::TextDelta(format!("chunk-{i}")))
                .unwrap();
        }
        drop(agent_tx);

        // 慢客户端：缓冲满后必须收到显式截断通知（转发器等待投递 2s，
        // 测试持续读取即可命中）。
        let mut slow_saw_truncation = false;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while let Ok(Some(event)) =
            tokio::time::timeout(std::time::Duration::from_millis(500), slow_rx.recv()).await
        {
            if matches!(&event, StreamEvent::Error(msg) if msg.contains("truncated")) {
                slow_saw_truncation = true;
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "truncation notice must arrive in time"
            );
        }
        assert!(slow_saw_truncation, "slow client must be truncated");

        // 健康客户端：不受影响，全量 24 条 + 通道正常关闭。
        let mut count = 0;
        while let Some(_event) = fast_rx.recv().await {
            count += 1;
        }
        assert_eq!(count, 24, "healthy client must receive every event");
    }
}
