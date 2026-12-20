use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// MCP 服务器配置（兼容 opencode.json / cursor / mcp.json 格式）。
/// `PartialEq` 供信任门控比较「合并结果 vs 用户层」，判定项目层是否贡献了条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// 预注册 OAuth client id（http transport 的 OAuth 登录用）。缺省时
    /// `mcp login` 尝试对 issuer 做动态客户端注册（DCR），失败则报错。
    #[serde(default)]
    pub oauth_client_id: Option<String>,
}

fn default_mcp_transport() -> String {
    "stdio".to_string()
}

/// `[mcp]` 段：MCP 按需披露（on-demand disclosure）配置。
///
/// 背景：启动时把每个 MCP server 的全部工具 schema 注入每一轮 LLM 请求，
/// 工具多时既烧 prompt token 也污染上下文。按需披露把工具折叠为一份
/// 轻量目录，由内置 `mcp_tools` 工具按需 search/enable，启用后的工具
/// 才进入后续请求的 tools 列表。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpConfig {
    /// 按需披露模式：
    /// - `"auto"`（默认）：MCP 工具总数超过 `disclosure_threshold` 才折叠；
    /// - `"always"`：只要配置了 MCP server 就折叠；
    /// - `"off"` / 其他取值：保持旧行为（全量注册进 registry）。
    #[serde(default = "default_mcp_on_demand")]
    pub on_demand: String,
    /// `auto` 模式的折叠阈值：MCP 工具总数 **大于** 该值才启用按需披露。
    /// 默认 15——低于此数时直接注入的 token 开销通常小于一次 search+enable
    /// 往返的额外轮次成本。
    #[serde(default = "default_mcp_disclosure_threshold")]
    pub disclosure_threshold: usize,
    /// 启动连接的整体 deadline（秒）。到期仍未连上的 server 不再阻塞
    /// 首个 turn：auto/always 模式下转后台继续连,工具连上后挂进按需
    /// 披露目录；off 模式下跳过并告警（对齐 pi v0.99.2「首 prompt 不等
    /// MCP 连接」语义）。0 视为默认值。
    #[serde(default = "default_mcp_startup_timeout_secs")]
    pub startup_timeout_seconds: u64,
    /// `dtcode mcp serve` 是否暴露写工具（batch11 S2）。缺省 false：只暴露只读
    /// 工具，写工具调用直接拒绝（stdio 无交互确认通道，automation 的
    /// restricted posture 同源）。显式开启后仍受工具自身 permission gate 约束。
    #[serde(default)]
    pub server_allow_write: bool,
}

fn default_mcp_startup_timeout_secs() -> u64 {
    10
}

fn default_mcp_on_demand() -> String {
    "auto".to_string()
}

fn default_mcp_disclosure_threshold() -> usize {
    15
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            on_demand: default_mcp_on_demand(),
            disclosure_threshold: default_mcp_disclosure_threshold(),
            startup_timeout_seconds: default_mcp_startup_timeout_secs(),
            server_allow_write: false,
        }
    }
}

impl McpConfig {
    /// 非法取值一律回落 `auto`（与 `[sandbox].os` 的 fail-closed 惯例一致，
    /// 但这里是纯性能开关，回落而非报错）。
    #[must_use]
    pub fn on_demand_mode(&self) -> &'static str {
        match self.on_demand.as_str() {
            "always" => "always",
            "off" => "off",
            _ => "auto",
        }
    }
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

impl PluginEntry {
    /// 转成运行期 MCP server 条目——`[[plugins]]` 与 `[[mcp_servers]]` 是同一
    /// 运行时形态的两种写法。`trusted_read_only_tools` 不参与转换。
    ///
    /// 放在 config 而不是 CLI 装配面：CLI 与 Desktop 各有一套 MCP 装配，信任
    /// 判定要逐条比对两段的条目，两边必须用同一份映射。
    #[must_use]
    pub fn to_mcp_server_entry(&self) -> McpServerEntry {
        McpServerEntry {
            name: self.name.clone(),
            transport: self.r#type.clone(),
            command: self.command.clone(),
            args: self.args.clone(),
            env: self.env.clone(),
            url: self.url.clone(),
            headers: self.headers.clone(),
            call_timeout_seconds: self.call_timeout_seconds,
            inherit_parent_env: self.inherit_parent_env,
            oauth_client_id: None,
        }
    }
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
