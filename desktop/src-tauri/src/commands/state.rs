//! 共享类型与全局状态。

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Serialize, Deserialize, Clone)]
pub struct FileNode {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

/// 同时运行的 turn 上限。取 2 的理由：并行 agent 各自持有完整上下文，token
/// 消耗成倍增长（实测单轮 GUI 会话已到 40 万 tokens），先给一个有实际收益又不
/// 至于失控的档位；要改只需改这里。
pub const MAX_CONCURRENT_TURNS: usize = 2;

#[derive(Deserialize, Clone)]
pub struct ToolEvent {
    pub event_type: String,
    pub data: String,
}

/// 进程内唯一的 AppHandle：事件信封靠它读「当前会话 id」。
///
/// 3a 阶段只有一条活跃会话，因此从 `AppState.session_id` 读到的就是本轮会话。
/// **3b 引入并行后必须改成「按 turn 传入会话 id」**——这是届时唯一要替换的点，
/// 也是现在不把这层逻辑散到 19 个构造点的原因（散开就改不动了）。
static APP_HANDLE: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

tokio::task_local! {
    /// 本轮 turn 的会话 id：由转发任务用 `.scope()` 绑定。
    ///
    /// 用 task-local 而不是全局静态，是因为并行后两个 turn 的事件在同一个进程
    /// 里交错发出——全局值会被另一个 turn 覆盖，task-local 天然按任务隔离。
    pub static EVENT_SESSION: String;
}

pub fn remember_app_handle(app: &tauri::AppHandle) {
    let _ = APP_HANDLE.set(app.clone());
}

/// 当前会话 id：优先取本轮 turn 绑定的 task-local，其次回落到 AppState。
///
/// 回落是必要的：斜杠命令（`/mode` 等）在 turn 之外发事件，那时没有 task-local。
fn current_event_session() -> String {
    if let Ok(id) = EVENT_SESSION.try_with(Clone::clone) {
        if !id.is_empty() {
            return id;
        }
    }
    use tauri::Manager;
    let Some(app) = APP_HANDLE.get() else {
        return String::new();
    };
    let state = app.state::<AppState>();
    // 先绑到局部：直接 return match 里的临时 guard 活不到函数返回。
    let session = match state.session_id.try_lock() {
        Ok(guard) => guard.clone(),
        Err(_) => String::new(),
    };
    session
}

impl Serialize for ToolEvent {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut event = serializer.serialize_struct("ToolEvent", 3)?;
        event.serialize_field("event_type", &self.event_type)?;
        event.serialize_field("data", &self.data)?;
        // 会话 id 由信封统一注入：调用方只关心事件类型与数据。
        event.serialize_field("session_id", &current_event_session())?;
        event.end()
    }
}

/// 全局状态：持有构建 agent 的组件（provider + registry + config）。
///
/// 不持有 agent 本身——agent 每次 chat_send 时重建，
/// 因为 `with_chunk_sender` 只能在构建时设置。
pub struct AppState {
    pub provider: Mutex<Option<Arc<dyn dtcloud_code_core::provider::Provider>>>,
    pub registry: Mutex<Option<Arc<dtcloud_code_core::tool::Registry>>>,
    pub session_id: Mutex<String>,
    /// 会话运行态注册表（每会话取消令牌 + 状态）：并行（PR3）的地基。
    /// `chat_cancel_token` 保留作兜底，正常路径走这里的会话级令牌。
    pub runtime: Mutex<super::runtime_registry::SessionRuntimeMap>,
    /// 并发闸门（3b）：最多允许同时跑这么多轮 turn，超出排队而不是报错。
    pub concurrency: tokio::sync::Semaphore,
    /// 按**工作根**缓存的工具注册表：工具实例的工作根在建表时固化，所以每根一套。
    /// 空路径键代表「没有 worktree，直接用项目目录」。
    pub registries: Mutex<
        std::collections::HashMap<std::path::PathBuf, Arc<dtcloud_code_core::tool::Registry>>,
    >,
    /// 按会话的事件缓冲：切回仍在后台跑的会话时用它回放缺口。
    ///
    /// `Arc` 是为了让 `chat_send` 里 spawn 的转发任务能持有一份克隆——那个任务
    /// 拿不到 `State`，只能捕获独立的所有权。
    pub events: Arc<Mutex<super::runtime_registry::EventBufferMap>>,
    pub initialized: Mutex<bool>,
    pub mcp_manager: Mutex<dtcloud_code_plugin::process::McpProcessManager>,
    /// 当前 chat turn 的取消令牌。agent 每次 chat_send 重建，
    /// 创建后把 `agent.cancel_token()` 存到这里；`chat_cancel` 触发它。
    /// CancellationToken clone 之间共享状态，无需持有 agent 本体。
    pub chat_cancel_token: Mutex<tokio_util::sync::CancellationToken>,
    /// 应用启动时刻（`AppState` 在 Tauri Builder 构造时建立）：资源面板的
    /// 「运行时长」从这里算，而不是面板首次打开的时刻。
    pub started_at: std::time::Instant,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            provider: Mutex::new(None),
            registry: Mutex::new(None),
            session_id: Mutex::new(String::new()),
            runtime: Mutex::new(super::runtime_registry::SessionRuntimeMap::new()),
            concurrency: tokio::sync::Semaphore::new(MAX_CONCURRENT_TURNS),
            registries: Mutex::new(std::collections::HashMap::new()),
            events: Arc::new(Mutex::new(std::collections::HashMap::new())),
            initialized: Mutex::new(false),
            mcp_manager: Mutex::new(dtcloud_code_plugin::process::McpProcessManager::new()),
            chat_cancel_token: Mutex::new(tokio_util::sync::CancellationToken::new()),
            started_at: std::time::Instant::now(),
        }
    }
}
