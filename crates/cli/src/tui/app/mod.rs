//! TUI application: key handling, event loop, and agent integration.

mod autopilot;
mod commands;
mod helpers;
mod keys;
mod mouse;
mod run;
mod runtime;
mod suggestion;

#[cfg(test)]
mod tests;

use crate::tui::state::App;
use ratatui::backend::CrosstermBackend;
use ratatui::prelude::*;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

pub use run::run_tui;

pub(crate) use helpers::{capture_tool_outputs, detect_local_ip, update_active_tool};
pub(crate) use mouse::handle_mouse_event;

use crate::tui::event::Event;

/// Configuration for the TUI chat loop.
pub struct TuiConfig {
    pub provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub agent_config: dtcloud_code_core::agent::AgentConfig,
    pub sandbox: Option<std::sync::Arc<dyn dtcloud_code_core::sandbox::FileSandbox>>,
    pub network_sandbox: Option<std::sync::Arc<dyn dtcloud_code_core::network::NetworkSandbox>>,
    pub config: dtcloud_code_config::Config,
    pub yolo: bool,
    /// M3：daemon attach 客户端（`chat_tui --daemon` 时 Some）——/bg 经
    /// /daemon/bg 在 daemon 内执行，跨 TUI 退出存活；前台 turn 仍本地。
    pub daemon_bg: Option<crate::commands::attach::AttachClient>,
    /// Shared usage log handle. Attached via `with_quota_log` so every
    /// `Chunk::Usage` from the provider is appended to
    /// `~/.dtcloud-code/usage.jsonl`. Same handle as the one passed to the
    /// `CheckQuota` tool in `setup_provider_and_registry`; sharing keeps the
    /// tool reads and the agent writes hitting the same file.
    pub quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    /// MCP 按需披露目录（[mcp].on_demand 折叠生效时 Some）。
    pub mcp_disclosure: Option<Arc<dtcloud_code_core::mcp_disclosure::McpDisclosure>>,
    /// Code Mode 句柄（透传给 AgentAssembly，注入嵌套调用权限闸）。
    pub codemode: Option<dtcloud_code_tool_codemode::CodeModeHandle>,
}

pub(crate) struct TuiSetup {
    pub(crate) provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    pub(crate) registry: Arc<dtcloud_code_core::tool::Registry>,
    pub(crate) config: dtcloud_code_config::Config,
    pub(crate) yolo: bool,
    /// M3：daemon attach 客户端（/bg 双模式）。
    pub(crate) daemon_bg: Option<crate::commands::attach::AttachClient>,
    pub(crate) quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    pub(crate) quota_config: Arc<dtcloud_code_config::quota::QuotaConfig>,
    pub(crate) shared_terminal: Arc<Mutex<Terminal<CrosstermBackend<std::io::Stdout>>>>,
    pub(crate) app: App,
    pub(crate) rx: mpsc::UnboundedReceiver<Event>,
    /// 事件发送端克隆：模型生成建议的后台任务经它回传
    /// [`Event::Suggestion`]（主循环消费后落到 `App.suggestion`）。
    pub(crate) suggestion_tx: mpsc::UnboundedSender<Event>,
    pub(crate) pause: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) base_system_prompt: String,
    pub(crate) plan_registry: Arc<dtcloud_code_core::tool::Registry>,
    pub(crate) webui_max_steps: u32,
    pub(crate) webui_max_subagent_depth: u32,
    pub(crate) webui_context_window: u32,
    pub(crate) agent: dtcloud_code_core::agent::Agent,
    pub(crate) project_key: String,
    pub(crate) extra_dirs: Vec<std::path::PathBuf>,
    pub(crate) current_sandbox_mode: dtcloud_code_permission::SandboxMode,
    /// Code Mode 句柄（TuiConfig 透传）：/mode 热切时回灌 gate 与宿主
    /// 防线（切片 3c）。
    pub(crate) codemode: Option<dtcloud_code_tool_codemode::CodeModeHandle>,
}
