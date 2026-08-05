use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// MCP 服务器配置（兼容 opencode.json / cursor / mcp.json 格式）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerEntry {
    pub name: String,
    /// Transport type: "stdio" (default) or "http".
    #[serde(default = "default_mcp_transport")]
    pub transport: String,
    /// Command to launch (stdio transport).
    #[serde(default)]
    pub command: String,
    /// Args for the command.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables.
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// URL (http transport).
    #[serde(default)]
    pub url: String,
    /// Static headers (http transport).
    #[serde(default)]
    pub headers: HashMap<String, String>,
    /// Per-server MCP call timeout.
    #[serde(default)]
    pub call_timeout_seconds: Option<u64>,
    /// 是否继承整个父进程环境变量到 MCP 子进程。默认 `false`：
    /// 子进程拿不到父进程的 `*_API_KEY` / OAuth token 等敏感凭据，
    /// 仅透传 PATH / HOME / LANG 等安全子集 + 此处 `env` 字段显式声明的变量。
    /// 极少数插件依赖大量父环境时显式置 true 作为逃生门。
    #[serde(default)]
    pub inherit_parent_env: bool,
}

fn default_mcp_transport() -> String {
    "stdio".to_string()
}

/// A plugin (MCP server) entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginEntry {
    pub name: String,
    /// Transport type: "stdio" (default) or "http".
    #[serde(default = "default_plugin_type")]
    pub r#type: String,
    /// Command to launch (stdio transport).
    #[serde(default)]
    pub command: String,
    /// Args for the command.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables.
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// URL (http transport).
    #[serde(default)]
    pub url: String,
    /// Static headers (http transport).
    #[serde(default)]
    pub headers: HashMap<String, String>,
    /// Per-server MCP call timeout.
    #[serde(default)]
    pub call_timeout_seconds: Option<u64>,
    /// 是否继承整个父进程环境变量到插件子进程。默认 `false`：子进程
    /// 拿不到父进程的 `*_API_KEY` / OAuth token 等敏感凭据，仅透传安全
    /// 子集 + 此处 `env` 字段显式声明的变量。极少数插件依赖大量父环境
    /// 时显式置 true 作为逃生门。
    #[serde(default)]
    pub inherit_parent_env: bool,
    /// Pre-trusted read-only tool names.
    #[serde(default)]
    pub trusted_read_only_tools: Vec<String>,
}

fn default_plugin_type() -> String {
    "stdio".to_string()
}

/// Hooks 配置段(对标参仓 AtomCode `hook/config_loader::HooksConfig` 軚量子集).
///
/// 档A 軚量只接 `hooks` 列表(对标参仓 `HooksConfig.hooks`);参仓另有
/// `webhooks` / `async_webhooks` 段(关联 webhook / async_batcher 重型执行器)
/// 留档B 后续重型。本段镜像 `core::hook::HooksConfig` 但独立定义在 config crate
/// ——config 不依赖 core(依赖方向 core → config 反向),两份手动同步。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HooksConfig {
    /// 启用的钩子列表(对标参仓 `HooksConfig.hooks`).
    #[serde(default)]
    pub hooks: Vec<HookConfig>,
}

/// A single hook definition from the user's configuration.
///
/// 对标参仓 AtomCode `hook::HookConfig`. `plugin_root` 字段(参仓有,关联
/// plugin crate)留档B 后续重型——本档軚量不接 plugin install dir 关联。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookConfig {
    /// Lifecycle event that triggers this hook. Snake-case name(对标参仓 serde rename):
    /// `pre_tool_use` / `post_tool_use` / `session_start` / `session_end` /
    /// `notification` / `user_prompt_submit`.
    pub event: String,
    /// Optional glob pattern to match against tool names. Only meaningful
    /// for `pre_tool_use` and `post_tool_use` events. Supported patterns:
    /// - empty / unset — matches everything (no filter)
    /// - `"*"` — matches everything (explicit wildcard)
    /// - `"foo"` — exact match
    /// - `"foo_*"` — prefix wildcard
    #[serde(default)]
    pub matcher: Option<String>,
    /// Shell command to execute when the hook fires.
    pub command: String,
    /// Maximum time (in milliseconds) the hook command may run before being
    /// killed. 对标参仓 `default_timeout_ms` = 10_000.
    #[serde(default = "default_hook_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_hook_timeout_ms() -> u64 {
    10_000
}

/// Webhook 通知配置段(对标参仓 `webhooks` 段的轻量子集).
/// 只做 outgoing HTTP POST 通知,不做 incoming 路由。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WebhooksConfig {
    /// 启用的 webhook 通知列表。
    #[serde(default)]
    pub webhooks: Vec<WebhookEntry>,
}

/// 单个 webhook 通知条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookEntry {
    /// Webhook URL (支持 Slack/钉钉/Discord/自定义)。
    pub url: String,
    /// 可选的事件过滤器: `post_tool_use` / `session_start` / `session_end`。
    /// 为空则匹配所有事件。
    #[serde(default)]
    pub on: Option<String>,
    /// 可选的工具名匹配模式(仅对 `post_tool_use` 有效)。
    #[serde(default)]
    pub matcher: Option<String>,
}
