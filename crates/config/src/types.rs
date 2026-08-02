//! Configuration types (mirrors dtcloud-code structure).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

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

    /// Network egress settings (independent of the file sandbox).
    #[serde(default)]
    pub network: NetworkConfig,

    /// Goal Mode settings (judge verification, etc.).
    #[serde(default)]
    pub goal: GoalConfig,

    /// Auto-distill settings (session-start trigger, 对标 MiMo
    /// `auto-dream.ts`). Manual `/distill` is unaffected.
    #[serde(default)]
    pub distill: DistillConfig,

    /// Plugin (MCP server) entries.
    #[serde(default)]
    pub plugins: Vec<PluginEntry>,

    /// Skills 兼容性配置 — 是否扫描 OpenCode/Claude Code 的 skills 目录。
    #[serde(default)]
    pub skill_compat: SkillCompatConfig,

    /// MCP 服务器（从 opencode.json / mcp.json 读取，与 plugins 合并）。
    #[serde(default)]
    pub mcp_servers: Vec<McpServerEntry>,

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
}

/// Managed output configuration — 对标 OpenCode V2 output bounding.
/// When a tool result exceeds `retention_threshold_bytes`, it is written to
/// `~/.dtcloud-code/outputs/<session>/<call_id>.txt` and only a summary
/// (head + stats + file path) is sent to the LLM. The model can then use
/// `read_file` to retrieve the full output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputConfig {
    /// Threshold in bytes. When a tool's output exceeds this, the full content
    /// is saved to disk and only a summary is sent inline. 0 = disable (default).
    #[serde(default)]
    pub retention_threshold_bytes: usize,

    /// Directory under which managed output files are stored. Relative paths
    /// are resolved against `~/.dtcloud-code/`. Default = "outputs".
    #[serde(default = "default_output_dir")]
    pub output_dir: String,
}

fn default_output_dir() -> String {
    "outputs".to_string()
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            retention_threshold_bytes: 0,
            output_dir: default_output_dir(),
        }
    }
}

/// Model routing configuration. When enabled, automatically selects the
/// appropriate model based on task type detection from the user's prompt.
/// 对标 oh-my-openagent model routing.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RoutingConfig {
    /// Whether automatic model routing is enabled.
    #[serde(default)]
    pub enabled: bool,

    /// Per-task-type routing rules.
    #[serde(default)]
    pub rules: RoutingRules,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoutingRules {
    /// Model for planning/architecture tasks (设计、架构、规划).
    #[serde(default)]
    pub plan: Option<String>,
    /// Model for coding tasks (编写、修改、重构代码).
    #[serde(default)]
    pub code: Option<String>,
    /// Model for review/audit tasks (审查、检查、安全审计).
    #[serde(default)]
    pub review: Option<String>,
    /// Model for explanation/analysis tasks (解释、分析、问答).
    #[serde(default)]
    pub explain: Option<String>,
    /// Default model when no rule matches.
    #[serde(default)]
    pub default: Option<String>,
}

/// 模型能力卡配置段 `[capabilities]`——控制能力漏斗路由的开关 + 运行时校准。
///
/// 这是阶段 4（能力漏斗路由）和阶段 8（运行时数据采集）的配置入口。
/// 默认全关闭，保持旧行为（单 provider + 旧 model_routing）。
///
/// ```toml
/// [capabilities]
/// # 启用能力漏斗路由（按 vision/tool_use/难度 联合选模型）
/// router_enabled = true
/// # 启用运行时能力卡校准（攒够样本后自动修正 reliability/能力位）
/// calibration_enabled = true
/// # 校准触发所需的最少样本数（冷启动保护，默认 20）
/// calibration_min_samples = 20
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilitiesConfig {
    /// 是否启用能力漏斗路由（vision/tool_use/long_context 硬门控 + 擅长打分 + 难度匹配）。
    /// 关闭时退回旧的 `model_routing`（按 plan/code/review/explain 关键词分类）。
    #[serde(default)]
    pub router_enabled: bool,
    /// 是否启用运行时能力卡校准。关闭时 capability_log 仍采集，但不自动应用 patches。
    #[serde(default)]
    pub calibration_enabled: bool,
    /// 校准触发的最少样本数（每个模型）。低于此值不校准（冷启动保护）。
    #[serde(default = "default_calibration_min_samples")]
    pub calibration_min_samples: usize,
}

impl Default for CapabilitiesConfig {
    fn default() -> Self {
        Self {
            router_enabled: false, // 默认关闭，保持旧行为
            calibration_enabled: false,
            calibration_min_samples: 20,
        }
    }
}

fn default_calibration_min_samples() -> usize {
    20
}

/// 失败降级链配置段 `[fallback]`——控制 `FallbackProvider` 的熔断行为。
///
/// ```toml
/// [fallback]
/// # 降级链是否启用（仅当配置了 ≥2 个 provider 时生效）
/// enabled = true
/// # 熔断阈值：连续失败 N 次后熔断该 provider
/// circuit_threshold = 3
/// # 熔断冷却时长（秒）
/// circuit_cooldown_secs = 60
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FallbackConfig {
    /// 是否启用降级链。默认 true（只要有多 provider 就自动启用）。
    /// 设为 false 可强制禁用降级（即便配了多 provider 也只用首选）。
    #[serde(default = "default_fallback_enabled")]
    pub enabled: bool,
    /// 熔断阈值：连续失败 N 次后熔断该 provider（短期内跳过它）。
    #[serde(default = "default_circuit_threshold")]
    pub circuit_threshold: u32,
    /// 熔断冷却时长（秒）。冷却期内该 provider 被跳过（除链末尾兜底位）。
    #[serde(default = "default_circuit_cooldown_secs")]
    pub circuit_cooldown_secs: u64,
}

impl Default for FallbackConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            circuit_threshold: 3,
            circuit_cooldown_secs: 60,
        }
    }
}

fn default_fallback_enabled() -> bool {
    true
}
fn default_circuit_threshold() -> u32 {
    3
}
fn default_circuit_cooldown_secs() -> u64 {
    60
}

/// 飞书（Feishu/Lark）Bot 配置。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FeishuConfig {
    /// 飞书应用 App ID（飞书开放平台管理后台获取）。
    #[serde(default)]
    pub app_id: String,
    /// 飞书应用 App Secret（飞书开放平台管理后台获取）。
    #[serde(default)]
    pub app_secret: String,
    /// 事件订阅的 Verification Token（飞书开放平台「事件订阅」页获取）。
    /// 配置后 webhook 会校验每个事件的 token，拒绝伪造请求；
    /// 留空则不做校验（启动时会打印警告）。
    #[serde(default)]
    pub verification_token: String,
}

/// A provider entry in config.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderEntry {
    pub name: String,
    pub kind: String,
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    /// Direct API key (takes precedence over api_key_env).
    #[serde(default)]
    pub api_key: String,
    /// Environment variable name holding the API key.
    #[serde(default)]
    pub api_key_env: String,
    /// Additional models offered by the same endpoint.
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub extra: HashMap<String, serde_json::Value>,
    /// User-facing short alias for the model (e.g. `claude-3-5-sonnet`). When
    /// set, the provider exposes it via `Provider::short_alias()` and the
    /// `Chunk::Usage` handler writes it into `UsageEntry.model_alias`. The
    /// wire-level `model` is still used for the API call. Defaults to
    /// `model` when unset. Fixes the Bug C2 mismatch between
    /// `[quota.X]` short names and the full wire model id.
    #[serde(default)]
    pub model_alias: Option<String>,
}

/// Tool configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolsConfig {
    /// Enabled built-in tools (empty = all).
    #[serde(default)]
    pub enabled: Vec<String>,
    /// Bash timeout in seconds.
    #[serde(default = "default_bash_timeout")]
    pub bash_timeout_seconds: u64,
}

fn default_bash_timeout() -> u64 {
    120
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            enabled: Vec::new(),
            bash_timeout_seconds: 120,
        }
    }
}

/// Permission configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionsConfig {
    /// Fallback mode: "ask", "allow", or "deny".
    #[serde(default = "default_permission_mode")]
    pub mode: String,
    /// Dual-axis override for file-editing tools (Tier 5A / ZCode "Auto Edit"):
    /// "allow"/"ask"/"deny". Empty = inherit `mode`. Lets the user keep edits
    /// flowing while still gating bash via `command_mode`.
    #[serde(default)]
    pub edit_mode: String,
    /// Dual-axis override for shell commands (Tier 5A): "allow"/"ask"/"deny".
    /// Empty = inherit `mode`.
    #[serde(default)]
    pub command_mode: String,
    /// Always-denied rules.
    #[serde(default)]
    pub deny: Vec<String>,
    /// Always-allowed rules.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Ask-first rules.
    #[serde(default)]
    pub ask: Vec<String>,
    /// Bash 工具子进程是否启用 env 隔离（默认 true）：
    /// - true  → 子进程拿不到父进程的 `*_API_KEY` / OAuth token 等敏感
    ///   凭据，仅透传 PATH / HOME / LANG 等安全子集 + 用户在
    ///   `env: { KEY = \"...\" }` 显式配置的变量。与 MCP/插件子进程的
    ///   凭据隔离策略保持一致（共享 `core::util::safe_env_subset`）。
    /// - false → 关闭隔离，让 bash 子进程继承父进程完整环境——
    ///   逃生门，极少数真的依赖父环境（如某些脚本硬编码 `$DEEPSEEK_API_KEY`）。
    ///
    /// 与 `dangerous_commands` 黑名单不同：本开关是**结构性**的环境
    /// 隔离，影响每一次 bash 调用；黑名单只针对单条命令模式。
    #[serde(default = "default_bash_safe_env")]
    pub bash_safe_env: bool,
}

fn default_permission_mode() -> String {
    "ask".to_string()
}

fn default_bash_safe_env() -> bool {
    true
}

impl Default for PermissionsConfig {
    fn default() -> Self {
        Self {
            mode: "ask".to_string(),
            edit_mode: String::new(),
            command_mode: String::new(),
            deny: Vec::new(),
            allow: Vec::new(),
            ask: Vec::new(),
            bash_safe_env: default_bash_safe_env(),
        }
    }
}

/// Agent configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Max tool-call rounds per turn（默认 200 防御性上限；显式配 0 = 不限）。
    ///
    /// 默认设上限是为防 `auto_mode` + 模型失控循环无限烧 token——
    /// 200 轮工具调用对正常任务已绰绰有余，触顶报 `MaxStepsExceeded`
    /// 比无限挂起更容易诊断。确有长任务需求时显式 `max_steps = 0`。
    #[serde(default = "default_max_steps")]
    pub max_steps: u32,
    /// Planner model (optional, for two-model collaboration).
    #[serde(default)]
    pub planner_model: Option<String>,
    /// Planner max steps.
    #[serde(default)]
    pub planner_max_steps: u32,
    /// Reasoning language: auto|zh|en.
    #[serde(default = "default_reasoning_language")]
    pub reasoning_language: String,
    /// Maximum nesting depth for the `subagent` tool (qwen-style nested
    /// sub-agents). 0 = subagent tool disabled; 1 = single layer (the
    /// historical behaviour, a sub-agent cannot spawn its own sub-agent);
    /// N>=2 = a sub-agent may spawn sub-agents up to N levels deep. The
    /// top-level agent runs at depth 0, so `max_subagent_depth=2` allows
    /// `agent → subagent → subagent` but blocks a third spawn.
    #[serde(default = "default_max_subagent_depth")]
    pub max_subagent_depth: u32,
    /// Effective token budget for the active provider (0 = use a 32K defensive
    /// floor). Drives tool-output truncation in the agent run loop — the
    /// universal char ceiling is `(ctx/8).min(32K).max(8K)` and the per-turn
    /// budget is `(ctx/4).min(64K).max(4K)`. 0 falls back to 32K so truncation
    /// still protects long sessions when the provider hasn't reported a window
    /// (对标参仓 `DefaultCtx::ctx_window` clamp).
    #[serde(default)]
    pub context_window: u32,
    /// Auto mode: continuously self-evaluate and continue until task is complete.
    /// Default false preserves the original step-by-step behaviour.
    #[serde(default)]
    pub auto_mode: bool,
}

fn default_reasoning_language() -> String {
    "auto".to_string()
}

fn default_max_steps() -> u32 {
    200
}

fn default_max_subagent_depth() -> u32 {
    1
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            max_steps: default_max_steps(),
            planner_model: None,
            planner_max_steps: 0,
            reasoning_language: "auto".to_string(),
            max_subagent_depth: 1,
            context_window: 0,
            auto_mode: false,
        }
    }
}

/// Guardian configuration (Codex `GuardianAssessment`): 执行 bash 前由模型
/// 评估命令风险等级，达到阈值即阻止自动执行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardianConfig {
    /// 总开关。默认关闭——每个 bash 调用多一次 LLM 往返（成本+延迟）。
    #[serde(default)]
    pub enabled: bool,
    /// 阻止阈值："high"（默认，high+critical 阻止）或 "critical"（仅 critical 阻止）。
    #[serde(default = "default_guardian_block_at")]
    pub block_at: String,
}

fn default_guardian_block_at() -> String {
    "high".to_string()
}

impl Default for GuardianConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            block_at: default_guardian_block_at(),
        }
    }
}

/// Sandbox configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SandboxConfig {
    /// Workspace root for file writes (empty = current dir).
    #[serde(default)]
    pub workspace_root: String,
    /// Extra directories where writes are allowed.
    #[serde(default)]
    pub allow_write: Vec<String>,
    /// Directories the agent must not read.
    #[serde(default)]
    pub forbid_read: Vec<String>,
    /// Subpaths forced read-only even when inside the writable workspace /
    /// `allow_write` dirs (Codex `default_read_only_subpaths_for_writable_root`).
    /// Use to protect lockfiles (`Cargo.lock`), build dirs (`target/`), vendored
    /// code, etc. Entries are canonicalized/normalized the same way as
    /// `allow_write`. Both files and directory prefixes match: a path is blocked
    /// for writing if it `starts_with` any entry here.
    #[serde(default)]
    pub read_only_paths: Vec<String>,
    /// Explicit deny ACL (Codex `FileSystemAccessMode::Deny`): no read AND no
    /// write, enforced in every sandbox mode including `danger-full-access`.
    /// Use for paths the agent must never touch (`~/.ssh`, key stores).
    #[serde(default)]
    pub deny_paths: Vec<String>,
    /// Extra writable roots with per-root read-only ACLs (Codex `WritableRoot`).
    /// TOML form:
    /// ```toml
    /// [[sandbox.writable_roots]]
    /// root = "/data/shared"
    /// read_only_subpaths = ["/data/shared/vendor"]
    /// ```
    #[serde(default)]
    pub writable_roots: Vec<WritableRootConfig>,
}

/// A writable root entry in `[sandbox]` config (see `SandboxConfig::writable_roots`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WritableRootConfig {
    /// Writable directory root.
    pub root: String,
    /// Subpaths inside `root` that stay read-only.
    #[serde(default)]
    pub read_only_subpaths: Vec<String>,
}

/// Network egress configuration (Codex `NetworkSandboxPolicy`). Mirrors the
/// file-only `SandboxConfig` as an independent network axis.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkConfig {
    /// Coarse preset: "enabled" (default, all egress), "restricted"
    /// (scheme + host allow-list), "disabled" (all egress blocked).
    /// Empty = derive from the active sandbox mode (`read-only` → disabled,
    /// otherwise enabled) so `/mode plan` disables egress without an
    /// explicit `[network]` section.
    #[serde(default)]
    pub mode: String,
    /// URL schemes the agent may use (empty = `["http", "https"]`).
    #[serde(default)]
    pub allowed_schemes: Vec<String>,
    /// Glob patterns for permitted hosts (`["*.github.com", "crates.io"]`).
    /// Empty = any host passes the scheme check.
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    /// Glob patterns for hosts always denied, even when otherwise allowed.
    #[serde(default)]
    pub denied_hosts: Vec<String>,
}

/// Goal Mode configuration (MiMo Goal/Stop Condition verification).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GoalConfig {
    /// Enable the independent judge model that verifies goal completion
    /// before marking a goal `Done` (guards against "optimistic early
    /// stop"). `false` (default) = trust the agent's own stop signal, as
    /// before this field existed.
    #[serde(default)]
    pub judge_enabled: bool,
    /// Provider/model name to use as the judge (empty = reuse the executor's
    /// provider, which is the cheapest path — a separate lighter model is
    /// recommended in production to avoid doubling cost on the main model).
    #[serde(default)]
    pub judge_model: String,
}

/// Auto-distill settings (对标 MiMo `auto-dream.ts` 的 `shouldAutoDistill`).
///
/// "Auto" here is **not** a cron scheduler — MiMo itself notes "mimocode has
/// no built-in scheduler" (`distill.txt` Phase 5). The trigger is checked once
/// at session start: if `auto` is on AND the last auto-distill session is older
/// than `interval_days` AND the project has enough history to be worth
/// consolidating, a background distill task is spawned. Otherwise skipped
/// silently. Manual `/distill` is unaffected by these settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DistillConfig {
    /// Enable the session-start auto-distill trigger. `false` (default) =
    /// only manual `/distill` runs, as before this field existed.
    #[serde(default)]
    pub auto: bool,
    /// Minimum days between two auto-distill runs (对标 MiMo
    /// `DEFAULT_DISTILL_INTERVAL_DAYS = 30`). The first auto-run also
    /// requires the project to be at least this old, so a fresh checkout
    /// does not immediately burn a distill pass on near-empty history.
    #[serde(default = "default_distill_interval_days")]
    pub interval_days: u32,
}

fn default_distill_interval_days() -> u32 {
    30
}

impl Default for DistillConfig {
    fn default() -> Self {
        Self {
            auto: false,
            interval_days: default_distill_interval_days(),
        }
    }
}

/// Skills 兼容性配置 — 控制是否扫描外部生态的 skills 目录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillCompatConfig {
    /// 是否扫描 .opencode/skills/ 目录
    #[serde(default = "default_true")]
    pub opencode: bool,
    /// 是否扫描 .claude/skills/ 目录
    #[serde(default = "default_true")]
    pub claude: bool,
    /// 是否扫描 .agents/skills/ 目录
    #[serde(default = "default_true")]
    pub agents: bool,
    /// 是否扫描 .atomcode/skills/ 目录
    #[serde(default = "default_true")]
    pub atomcode: bool,
}

fn default_true() -> bool {
    true
}

impl Default for SkillCompatConfig {
    fn default() -> Self {
        Self {
            opencode: true,
            claude: true,
            agents: true,
            atomcode: true,
        }
    }
}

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

/// Resolve the API key from the environment variable named in `api_key_env`.
#[must_use]
pub fn resolve_api_key(api_key_env: &str) -> Option<String> {
    std::env::var(api_key_env).ok()
}

/// Resolve Feishu credentials from environment variables.
/// Priority: environment variables > config file values.
/// Returns `Some((app_id, app_secret))` when both are configured.
pub fn resolve_feishu_creds(app_id: &str, app_secret: &str) -> Option<(String, String)> {
    let id = std::env::var("FEISHU_APP_ID").or_else(|_| {
        if app_id.is_empty() {
            Err(std::env::VarError::NotPresent)
        } else {
            Ok(app_id.to_string())
        }
    });
    let secret = std::env::var("FEISHU_APP_SECRET").or_else(|_| {
        if app_secret.is_empty() {
            Err(std::env::VarError::NotPresent)
        } else {
            Ok(app_secret.to_string())
        }
    });
    match (id, secret) {
        (Ok(id), Ok(secret)) if !id.is_empty() && !secret.is_empty() => Some((id, secret)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goal_config_defaults_to_disabled() {
        let g = GoalConfig::default();
        assert!(!g.judge_enabled);
        assert!(g.judge_model.is_empty());
    }

    #[test]
    fn goal_config_parses_from_toml() {
        let toml_text = r#"
judge_enabled = true
judge_model = "deepseek-chat"
"#;
        let g: GoalConfig = toml::from_str(toml_text).unwrap();
        assert!(g.judge_enabled);
        assert_eq!(g.judge_model, "deepseek-chat");
    }

    #[test]
    fn goal_config_empty_toml_uses_defaults() {
        let g: GoalConfig = toml::from_str("").unwrap();
        assert!(!g.judge_enabled);
        assert!(g.judge_model.is_empty());
    }

    #[test]
    fn config_includes_goal_section() {
        let toml_text = r#"
[goal]
judge_enabled = true
"#;
        let c: Config = toml::from_str(toml_text).unwrap();
        assert!(c.goal.judge_enabled);
    }

    #[test]
    fn distill_config_defaults_to_disabled() {
        let d = DistillConfig::default();
        assert!(!d.auto);
        assert_eq!(d.interval_days, 30);
    }

    #[test]
    fn distill_config_parses_from_toml() {
        let toml_text = r#"
auto = true
interval_days = 7
"#;
        let d: DistillConfig = toml::from_str(toml_text).unwrap();
        assert!(d.auto);
        assert_eq!(d.interval_days, 7);
    }

    #[test]
    fn distill_config_empty_toml_uses_defaults() {
        let d: DistillConfig = toml::from_str("").unwrap();
        assert!(!d.auto);
        assert_eq!(d.interval_days, 30);
    }

    #[test]
    fn config_includes_distill_section() {
        let toml_text = r#"
[distill]
auto = true
"#;
        let c: Config = toml::from_str(toml_text).unwrap();
        assert!(c.distill.auto);
    }

    // ── HooksConfig 段(对标参仓 AtomCode hook/config_loader) ──────

    #[test]
    fn hooks_config_defaults_to_empty() {
        let h = HooksConfig::default();
        assert!(h.hooks.is_empty());
    }

    #[test]
    fn hooks_config_parses_from_toml() {
        let toml_text = r#"
[[hooks]]
event = "pre_tool_use"
matcher = "bash"
command = "echo pre"
timeout_ms = 5000

[[hooks]]
event = "session_start"
command = "echo hi"
"#;
        let h: HooksConfig = toml::from_str(toml_text).unwrap();
        assert_eq!(h.hooks.len(), 2);
        assert_eq!(h.hooks[0].event, "pre_tool_use");
        assert_eq!(h.hooks[0].matcher.as_deref(), Some("bash"));
        assert_eq!(h.hooks[0].command, "echo pre");
        assert_eq!(h.hooks[0].timeout_ms, 5000);
        assert_eq!(h.hooks[1].event, "session_start");
        assert!(h.hooks[1].matcher.is_none());
        assert_eq!(h.hooks[1].timeout_ms, 10_000); // default
    }

    #[test]
    fn hooks_config_empty_toml_uses_defaults() {
        let h: HooksConfig = toml::from_str("").unwrap();
        assert!(h.hooks.is_empty());
    }

    #[test]
    fn config_includes_hooks_section() {
        let toml_text = r#"
[hooks]
[[hooks.hooks]]
event = "session_end"
command = "echo bye"
"#;
        let c: Config = toml::from_str(toml_text).unwrap();
        assert_eq!(c.hooks.hooks.len(), 1);
        assert_eq!(c.hooks.hooks[0].event, "session_end");
        assert_eq!(c.hooks.hooks[0].command, "echo bye");
    }

    #[test]
    fn feishu_config_defaults_to_empty() {
        let f = FeishuConfig::default();
        assert!(f.app_id.is_empty());
        assert!(f.app_secret.is_empty());
    }

    #[test]
    fn feishu_config_parses_from_toml() {
        let toml_text = r#"
app_id = "cli_123"
app_secret = "secret123"
"#;
        let f: FeishuConfig = toml::from_str(toml_text).unwrap();
        assert_eq!(f.app_id, "cli_123");
        assert_eq!(f.app_secret, "secret123");
    }

    #[test]
    fn config_includes_feishu_section() {
        let toml_text = r#"
[feishu]
app_id = "cli_456"
app_secret = "secret456"
"#;
        let c: Config = toml::from_str(toml_text).unwrap();
        assert_eq!(c.feishu.app_id, "cli_456");
        assert_eq!(c.feishu.app_secret, "secret456");
    }

    #[test]
    #[serial_test::serial]
    fn feishu_creds_resolve_from_env() {
        std::env::set_var("FEISHU_APP_ID", "env_id");
        std::env::set_var("FEISHU_APP_SECRET", "env_secret");
        let creds = resolve_feishu_creds("", "");
        assert!(creds.is_some());
        let (id, secret) = creds.unwrap();
        assert_eq!(id, "env_id");
        assert_eq!(secret, "env_secret");
        std::env::remove_var("FEISHU_APP_ID");
        std::env::remove_var("FEISHU_APP_SECRET");
    }

    #[test]
    #[serial_test::serial]
    fn feishu_creds_resolve_from_config_fallback() {
        std::env::remove_var("FEISHU_APP_ID");
        std::env::remove_var("FEISHU_APP_SECRET");
        let creds = resolve_feishu_creds("cfg_id", "cfg_secret");
        assert!(creds.is_some());
        let (id, secret) = creds.unwrap();
        assert_eq!(id, "cfg_id");
        assert_eq!(secret, "cfg_secret");
    }

    #[test]
    #[serial_test::serial]
    fn feishu_creds_missing_is_none() {
        std::env::remove_var("FEISHU_APP_ID");
        std::env::remove_var("FEISHU_APP_SECRET");
        let creds = resolve_feishu_creds("", "");
        assert!(creds.is_none());
    }

    #[test]
    #[serial_test::serial]
    fn feishu_creds_env_overrides_config() {
        std::env::set_var("FEISHU_APP_ID", "env_id");
        std::env::set_var("FEISHU_APP_SECRET", "env_secret");
        let creds = resolve_feishu_creds("cfg_id", "cfg_secret");
        let (id, secret) = creds.unwrap();
        assert_eq!(id, "env_id");
        assert_eq!(secret, "env_secret");
        std::env::remove_var("FEISHU_APP_ID");
        std::env::remove_var("FEISHU_APP_SECRET");
    }

    #[test]
    fn agent_max_steps_defaults_to_defensive_cap() {
        // 缺省 → 200 防御性上限（防 auto_mode 失控无限烧 token）。
        let c: Config = toml::from_str("").unwrap();
        assert_eq!(c.agent.max_steps, 200);
        // 显式 0 = 不限（长任务逃生门）。
        let c: Config = toml::from_str("[agent]\nmax_steps = 0").unwrap();
        assert_eq!(c.agent.max_steps, 0);
    }

    #[test]
    fn config_includes_quota_section() {
        let toml = r#"
[quota.claude-3-5-sonnet]
window = "rolling"
window_hours = 5
tokens_per_window = 200_000
"#;
        let c: Config = toml::from_str(toml).expect("parse config with quota");
        assert!(
            c.quota.models.contains_key("claude-3-5-sonnet"),
            "expected quota model key parsed under Config.quota"
        );
    }
}
