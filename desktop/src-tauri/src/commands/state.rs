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

#[derive(Serialize, Deserialize, Clone)]
pub struct ToolEvent {
    pub event_type: String,
    pub data: String,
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
            initialized: Mutex::new(false),
            mcp_manager: Mutex::new(dtcloud_code_plugin::process::McpProcessManager::new()),
            chat_cancel_token: Mutex::new(tokio_util::sync::CancellationToken::new()),
            started_at: std::time::Instant::now(),
        }
    }
}
