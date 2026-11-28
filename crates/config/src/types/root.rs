use super::*;
use serde::{Deserialize, Serialize};

/// Top-level configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    /// Default model reference (provider name or provider/model).
    #[serde(default)]
    pub default_model: String,

    /// Vision-capable model reference for image tasks (provider name or
    /// `provider/model`). Mirrors mimo/OpenCode `vision_model`. If unset, the
    /// agent auto-selects the first vision-capable provider configured (in-house
    /// /国产 VL preferred, e.g. glm-4v / qwen-vl-plus / deepseek-vl2 / claude).
    /// When the active model is NOT vision-capable and a vision model resolves,
    /// the system prompt injects a `<vision-capability>` notice telling the
    /// agent it cannot see images and must dispatch a vision subagent for any
    /// image task.
    #[serde(default)]
    pub vision_model: Option<String>,

    /// UI language (empty = auto-detect).
    #[serde(default)]
    pub language: Option<String>,

    /// Provider entries.
    #[serde(default)]
    pub providers: Vec<ProviderEntry>,

    /// 内置免费通道（DT-AI-Free）的网关地址覆盖：留空用官方默认中转，
    /// 自建/切换中转站时填 OpenAI 兼容基地址。环境变量
    /// `DTCODE_FREE_GATEWAY_URL` 优先于此字段。
    #[serde(default)]
    pub free_gateway_url: String,

    /// 设备展示名（免费网关管理后台认设备用）：留空回退主机名。
    #[serde(default)]
    pub device_name: Option<String>,

    /// Tool settings.
    #[serde(default)]
    pub tools: ToolsConfig,

    /// Permission settings.
    #[serde(default)]
    pub permissions: PermissionsConfig,

    /// Agent settings.
    #[serde(default)]
    pub agent: AgentConfig,

    /// Sandbox settings.
    #[serde(default)]
    pub sandbox: SandboxConfig,

    /// Guardian (LLM 命令风险审查器) settings.
    #[serde(default)]
    pub guardian: GuardianConfig,

    /// 系统级验证闭环（system verify）settings。
    #[serde(default)]
    pub verify: VerifyConfig,

    /// Network egress settings (independent of the file sandbox).
    #[serde(default)]
    pub network: NetworkConfig,

    /// Goal Mode settings (judge verification, etc.).
    #[serde(default)]
    pub goal: GoalConfig,

    /// Chat 输入交互设置（`[chat]` 段，见 [`ChatConfig`]）：TUI「下一步
    /// 建议」等输入框行为的开关。
    #[serde(default)]
    pub chat: ChatConfig,

    /// 任务级恢复点设置（`[checkpoint]` 段，见 [`CheckpointConfig`]）。
    #[serde(default)]
    pub checkpoint: CheckpointConfig,

    /// TUI 界面设置（`[ui]` 段，见 [`UiConfig`]）：状态栏构成等。
    #[serde(default)]
    pub ui: UiConfig,

    /// Auto-distill settings (session-start trigger, 对标 MiMo
    /// `auto-dream.ts`). Manual `/distill` is unaffected.
    #[serde(default)]
    pub distill: DistillConfig,

    /// Plugin (MCP server) entries.
    #[serde(default)]
    pub plugins: Vec<PluginEntry>,

    /// 插件市场索引源（`[plugin_market]` 段，见 [`PluginMarketConfig`]）。
    #[serde(default)]
    pub plugin_market: PluginMarketConfig,

    /// Skills 兼容性配置 — 是否扫描 OpenCode/Claude Code 的 skills 目录。
    #[serde(default)]
    pub skill_compat: SkillCompatConfig,

    /// MCP 服务器（从 opencode.json / mcp.json 读取，与 plugins 合并）。
    #[serde(default)]
    pub mcp_servers: Vec<McpServerEntry>,

    /// MCP 按需披露配置（`[mcp]` 段，见 [`McpConfig`]）。
    #[serde(default)]
    pub mcp: McpConfig,
    /// `[codemode]`:Code Mode 配置(默认关闭)。
    #[serde(default)]
    pub codemode: CodemodeConfig,

    /// Hooks 配置段(对标参仓 AtomCode `hook/config_loader::HooksConfig` 軚量子集).
    /// 档A 軚量只接 `hooks` 列表;参仓另有 `webhooks`/`async_webhooks` 段(关联
    /// webhook/async_batcher 重型执行器)留档B 后续重型。
    #[serde(default)]
    pub hooks: HooksConfig,

    /// Webhook 通知配置段。工具执行完成后向指定 URL 发送 HTTP POST 通知。
    /// 对标参仓 `webhooks` 段的轻量子集——只做 outgoing 通知,不做 incoming 路由。
    #[serde(default)]
    pub webhooks: WebhooksConfig,

    /// 飞书（Feishu/Lark）Bot 配置。用于 `dtcode feishu` 子命令:
    /// 接收飞书 Webhook 事件 (`im.message.receive_v1`),将消息发送给 Agent 处理,
    /// 再通过飞书 API 回复消息。App 凭证优先从环境变量读取:
    /// `FEISHU_APP_ID` / `FEISHU_APP_SECRET`。
    #[serde(default)]
    pub feishu: FeishuConfig,

    /// Per-model token quota configuration. Loaded from `[quota.<model>]`.
    /// When empty (default), `/usage` and `check_quota` report "no quota configured".
    #[serde(default)]
    pub quota: crate::quota::QuotaConfig,

    /// Managed output configuration. Controls whether large tool outputs are
    /// written to disk instead of being sent inline to the LLM.
    #[serde(default)]
    pub output: OutputConfig,

    /// Model routing configuration. When enabled, different task types
    /// (plan/code/review/explain) are automatically routed to different
    /// models. Eliminates manual /model switching. 对标 oh-my-openagent.
    #[serde(default)]
    pub routing: RoutingConfig,

    /// 模型能力卡配置——控制能力漏斗路由（阶段 4）的开关 + 运行时校准。
    /// 详见 [`CapabilitiesConfig`]。
    #[serde(default)]
    pub capabilities: CapabilitiesConfig,

    /// 失败降级链配置——控制 [`FallbackProvider`] 的熔断阈值/冷却时长。
    /// 详见 [`FallbackConfig`]。
    #[serde(default)]
    pub fallback: FallbackConfig,

    /// 工作区信任模型（Batch 6.3 ①）。
    ///
    /// 该段**只在用户级** `~/.dtcloud-code/config.toml` 生效：项目级同名段
    /// 不参与信任判定（见 [`crate::trust`]），否则不受信项目可以自我授权。
    /// 加载器也不会把项目层这段合并进运行时配置。
    #[serde(default)]
    pub workspace: WorkspaceConfig,

    /// daemon 连接模式（Batch 7.2 M4，RFC §D3）：`in_process`（默认）|
    /// `shared`。仅影响客户端（Desktop/TUI attach），不改变 daemon 自身的
    /// opt-in 生命周期（D6-1：永不隐式拉起）。
    #[serde(default)]
    pub daemon: DaemonConfig,

    /// OpenTelemetry metrics 导出（`[telemetry]` 段，见 [`TelemetryConfig`]）：
    /// 默认关，任何失败静默降级。
    #[serde(default)]
    pub telemetry: TelemetryConfig,
}

/// 工作区信任配置（`[workspace]` 段）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    /// 受信工作区路径：绝对路径，或目录前缀（尾部 `/**` 等价于该目录及所有子目录）。
    /// 未命中时项目级 hooks / MCP 一律降级停用（fail-closed）。
    #[serde(default)]
    pub trusted_paths: Vec<String>,
}
