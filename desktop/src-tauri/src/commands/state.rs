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
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    pub id: String,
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
    pub initialized: Mutex<bool>,
    pub mcp_manager: Mutex<dtcloud_code_plugin::process::McpProcessManager>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            provider: Mutex::new(None),
            registry: Mutex::new(None),
            session_id: Mutex::new(String::new()),
            initialized: Mutex::new(false),
            mcp_manager: Mutex::new(dtcloud_code_plugin::process::McpProcessManager::new()),
        }
    }
}
