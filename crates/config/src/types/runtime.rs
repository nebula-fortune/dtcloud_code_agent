use serde::{Deserialize, Serialize};

/// `[daemon]`：daemon 连接模式（Batch 7.2 M4，RFC §D3 Desktop 行）。
///
/// Desktop/TUI 等客户端默认在本进程内自建 Agent（现状行为，`in_process`）;
/// 显式切换为 `shared` 后，chat 流与 session 列表经 IPC 走共享 daemon
/// （`dtcode daemon start`）。改配置后需重启客户端生效。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonConfig {
    /// 连接模式：`in_process`（默认）| `shared`。
    #[serde(default)]
    pub mode: DaemonMode,
}

/// 客户端连接模式。序列化用小写下划线（TOML 形态与配置文件其它枚举一致）。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DaemonMode {
    /// 本进程直调（现状，默认）：不依赖 daemon，行为与 M4 之前一致。
    #[default]
    InProcess,
    /// 共享 daemon：turns/session 经 IPC 走 `dtcode daemon start` 的常驻
    /// 进程（bg 任务跨客户端退出存活的前提）。
    Shared,
}

impl DaemonMode {
    /// 解析配置/命令行传入的模式字符串；非法值返回 None（调用方报错）。
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "in_process" | "in-process" | "local" => Some(Self::InProcess),
            "shared" | "daemon" => Some(Self::Shared),
            _ => None,
        }
    }

    /// TOML/展示形态的规范字符串。
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InProcess => "in_process",
            Self::Shared => "shared",
        }
    }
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

/// `[codemode]`:Code Mode(模型写 JS 编排工具,QuickJS 沙箱)。
/// 竞品收敛方向(pi codemode / OpenCode v2 execute),切片 1-2 只桥接
/// 只读工具;默认关闭(opt-in 灰度)。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodemodeConfig {
    /// 是否注册 `codemode` 工具(默认 false)。
    #[serde(default)]
    pub enabled: bool,
    /// 桥接进沙箱的工具白名单。**白名单即授权**（切片 3b）：显式配置写
    /// 工具即允许其进入桥接表，脚本内每个嵌套调用仍逐个过 permission
    /// gate；找不到的名字跳过并告警。默认只读四件套:读文件/列目录/文件名
    /// 匹配/内容搜索。
    #[serde(default = "default_codemode_tools")]
    pub tools: Vec<String>,
    /// 是否把 MCP 按需披露目录的工具也挂进沙箱(默认 false)。挂入后
    /// 模型可在脚本里直接调 `tools.mcp__<server>__<tool>(args)`,MCP
    /// 工具 schema 不再占用请求目录(由 codemode 的预算目录 + searchTools
    /// 发现兜底);非只读的 MCP 工具会使 codemode 本体 read_only 翻 false。
    #[serde(default)]
    pub include_mcp: bool,
    /// codemode 目录预算(字符,默认 12000)。超出截断并标注 PARTIAL,
    /// 未列出工具仍可按精确名调用/经 searchTools 发现。
    #[serde(default = "default_catalog_budget_chars")]
    pub catalog_budget_chars: usize,
    /// searchTools 返回上限(默认 20)。
    #[serde(default = "default_search_limit")]
    pub search_limit: usize,
    /// 嵌套调用并发准入上限(Semaphore,默认 2,对标 Pi worker admission)。
    #[serde(default = "default_nested_concurrency")]
    pub nested_concurrency: usize,
    /// 单个嵌套调用的执行 deadline(毫秒,默认 30000;0 = 不限时)。
    #[serde(default = "default_nested_deadline_ms")]
    pub nested_deadline_ms: u64,
}

fn default_codemode_tools() -> Vec<String> {
    ["read_file", "ls", "glob", "grep"]
        .into_iter()
        .map(String::from)
        .collect()
}

fn default_catalog_budget_chars() -> usize {
    12_000
}

fn default_search_limit() -> usize {
    20
}

fn default_nested_concurrency() -> usize {
    2
}

fn default_nested_deadline_ms() -> u64 {
    30_000
}

impl Default for CodemodeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            tools: default_codemode_tools(),
            include_mcp: false,
            catalog_budget_chars: default_catalog_budget_chars(),
            search_limit: default_search_limit(),
            nested_concurrency: default_nested_concurrency(),
            nested_deadline_ms: default_nested_deadline_ms(),
        }
    }
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            enabled: Vec::new(),
            bash_timeout_seconds: 120,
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
    /// 后台子代理并发上限（`subagent bg:true`，15.2b / D-01 §4）。
    /// 0 = 禁用后台子代理；daemon 全局上限由状态源（15.3a）另行施加。
    #[serde(default = "default_bg_concurrency")]
    pub bg_concurrency: u32,
    /// 后台子代理内部再 spawn 后台子代理：默认禁止（扇出深度 1）。
    #[serde(default)]
    pub allow_nested_bg: bool,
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
    /// Prompt-cache 空闲预热(默认关):turn 结束后空闲期间每 4 分钟发
    /// 同前缀、max_tokens=1 的保活请求续命缓存。有真实成本,详见 README。
    #[serde(default)]
    pub cache_warming: bool,
    /// 预留开关(默认关):expect_tag 失配时的旧快照 remap(omp 第二级恢复)。
    /// 需要会话级 read 快照存储,当前无实现方——batch8 RFC S3 仅留位,
    /// 实现落地前开启无效果。
    #[serde(default)]
    pub expect_tag_remap: bool,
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

fn default_bg_concurrency() -> u32 {
    4
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            max_steps: default_max_steps(),
            planner_model: None,
            planner_max_steps: 0,
            reasoning_language: "auto".to_string(),
            max_subagent_depth: 1,
            bg_concurrency: default_bg_concurrency(),
            allow_nested_bg: false,
            context_window: 0,
            auto_mode: false,
            cache_warming: false,
            expect_tag_remap: false,
        }
    }
}

/// 系统级验证闭环（system verify）配置，来自 `dtcloud-code.toml` 的 `[verify]` 段。
///
/// 模型在一轮 turn 内编辑过文件、但未跑过成功的构建/验证命令就要结束时，
/// 系统代替模型执行验证命令：失败则把输出回灌给模型继续修复，直至通过
/// 或达到 `max_rounds` 上限。无可用验证命令（既未显式配置、也无法从工作区
/// 推断）时，自动降级为提示式 verify nudge，行为与未启用时一致。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyConfig {
    /// 是否启用系统级验证。默认 true；无可用命令时无副作用。
    #[serde(default = "default_verify_enabled")]
    pub enabled: bool,
    /// 最大验证-修复轮数。默认 3；达到上限后注入"报告失败"指令并结束。
    #[serde(default = "default_verify_max_rounds")]
    pub max_rounds: u32,
    /// 单次验证命令超时秒数，超时视为失败。默认 180。
    #[serde(default = "default_verify_timeout_secs")]
    pub timeout_secs: u64,
    /// 显式验证命令（每个元素一条完整 shell 命令行，多条按顺序串联执行，
    /// 任一失败即停）。空 = 按工作区自动推断（Cargo.toml → `cargo check
    /// --workspace`；package.json 含 typecheck/check 脚本时对应 npm run）。
    #[serde(default)]
    pub commands: Vec<String>,
}

fn default_verify_enabled() -> bool {
    true
}

fn default_verify_max_rounds() -> u32 {
    3
}

fn default_verify_timeout_secs() -> u64 {
    180
}

impl Default for VerifyConfig {
    fn default() -> Self {
        Self {
            enabled: default_verify_enabled(),
            max_rounds: default_verify_max_rounds(),
            timeout_secs: default_verify_timeout_secs(),
            commands: Vec::new(),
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

/// TUI 界面配置（`[ui]` 段）。逐段开关只覆盖「信息展示」段；turn 状态、
/// 模式与活动标记（自动驾驶/旁路）是交互反馈，常驻不可关。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiConfig {
    /// 状态栏快捷键提示栏（`Tab Mode · ^B Explorer · …`）。关掉可给
    /// 分支名 / 长路径 / 自动驾驶标记腾出空间。
    #[serde(default = "default_true")]
    pub status_shortcuts: bool,
    /// 状态栏 Git 分支段（`⎇ branch`）。窄终端 / 非工作树目录可关。
    #[serde(default = "default_true")]
    pub status_git: bool,
    /// 状态栏右侧 tokens + 会话耗时段。已从别处（资源面板/配额日志）
    /// 观察用量的用户可关。
    #[serde(default = "default_true")]
    pub status_tokens: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            status_shortcuts: true,
            status_git: true,
            status_tokens: true,
        }
    }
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
    /// Goal token 预算封顶（batch13，对标 Qwen Code）：该目标跨全部
    /// turn/resume 累计的 prompt+completion token 上限。耗尽不是硬杀——
    /// 软收尾一轮 + 生成 handoff note + 目标转 Paused；显式重算后才放行
    /// 续跑。`0`（默认）= 不限。
    #[serde(default)]
    pub budget_tokens: u64,
}

/// Chat 输入交互配置（`[chat]` 段）。
///
/// 注意：字段默认值方向不一（`prompt_suggestions` 默认开、
/// `model_suggestions` 默认关），`merge_into` 的「偏离默认才整体覆盖」
/// 判定用整段与 `Default` 比较（见 [`crate::loader`] 注释）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatConfig {
    /// TUI「下一步建议」（对标 MiniMax Code `promptSuggestion`）：turn 结束
    /// 且输入为空时，灰色推荐一条「可能想说的下一句」，Tab 整句填入；
    /// 任意打字即失效。规则引擎本地生成，零成本零延迟。
    #[serde(default = "default_true")]
    pub prompt_suggestions: bool,
    /// 模型生成建议（完全对齐 MiniMax 的生成路线，**默认关**——每轮 turn 后
    /// 一次轻量模型调用，成本需知情开启）：规则建议之外，后台用当前模型
    /// 生成「下一个可能的输入」异步回传，仅做占位（不进自动驾驶链）。8s
    /// 超时，失败静默保留规则建议。
    #[serde(default)]
    pub model_suggestions: bool,
}

impl Default for ChatConfig {
    fn default() -> Self {
        Self {
            prompt_suggestions: true,
            model_suggestions: false,
        }
    }
}

/// 任务级恢复点配置（`[checkpoint]` 段，见 `core::checkpoint`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointConfig {
    /// turn 结束自动打点（本地 git tag `dtcloud/cp-*`，不随 push 上远端）：
    /// 有文件改动且 turn 有终态时打点，可 `/checkpoint restore` 回滚。
    /// 默认开；tag 只进本地仓库，嫌多可关。
    #[serde(default = "default_true")]
    pub auto: bool,
}

impl Default for CheckpointConfig {
    fn default() -> Self {
        Self { auto: true }
    }
}

/// 插件市场配置（对标 Harness `ctx.pluginMarket` 的"用户可配置索引源"形态）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginMarketConfig {
    /// 索引源 URL：返回插件目录 JSON（`{version, plugins:[{name,description,
    /// url,tags?,official?}]}`）。空 = 市场功能关闭（`plugin install` 仍接受
    /// git URL）。索引只负责发现，安装仍走既有 git clone 管道。
    #[serde(default)]
    pub index_url: String,
    /// 索引缓存 TTL（秒，默认 3600）：TTL 内 list/install 零网络。
    #[serde(default)]
    pub cache_ttl_secs: Option<u64>,
}

/// OpenTelemetry metrics 导出（`[telemetry]` 段，默认关）。
///
/// 对标 Gemini CLI 的 `[telemetry]` / Claude Code 的 OTEL 导出。任何导出失败
/// 均静默降级——遥测不得影响主流程（schema_metrics 既有原则）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetryConfig {
    /// 总开关。false（默认）= 全局 noop（meter 无导出器、JSONL 不写）。
    #[serde(default)]
    pub enabled: bool,
    /// OTLP endpoint（http-proto 协议，语义对齐 `OTEL_EXPORTER_OTLP_ENDPOINT`，
    /// 如 `http://localhost:4318`）。空 = 不导出 OTLP。
    #[serde(default)]
    pub otlp_endpoint: String,
    /// 周期导出间隔（秒，默认 60）。
    #[serde(default = "default_telemetry_export_interval_secs")]
    pub export_interval_secs: u64,
    /// 本地 JSONL 审计流（`~/.dtcloud-code/telemetry.jsonl`，0o600），
    /// 与 OTLP 相互独立：true 才写。
    #[serde(default)]
    pub jsonl: bool,
}

fn default_telemetry_export_interval_secs() -> u64 {
    60
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            otlp_endpoint: String::new(),
            export_interval_secs: default_telemetry_export_interval_secs(),
            jsonl: false,
        }
    }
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
