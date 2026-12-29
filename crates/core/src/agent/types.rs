//! Agent types: StreamEvent, PermissionGate, AgentConfig.
//!
//! Agent: the main loop that drives provider → tool calls → provider → ...

pub(crate) use crate::network::NetworkSandbox;
pub(crate) use crate::provider::Provider;
pub(crate) use crate::sandbox::FileSandbox;
pub(crate) use crate::session::Session;
use crate::tool::Registry;
use dtcloud_code_config::OutputConfig;
use dtcloud_code_config::RoutingConfig;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// 跨客户端统一的单轮任务状态。
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize, ts_rs::TS,
)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../packages/shared-ui/src/types/generated/")]
pub enum TurnStatus {
    Queued,
    #[default]
    Running,
    Waiting,
    Failed,
    Cancelled,
    Completed,
}

impl TurnStatus {
    #[must_use]
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Waiting)
    }

    #[must_use]
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Failed | Self::Cancelled | Self::Completed)
    }
}

/// 一轮中执行的命令及其结果。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../packages/shared-ui/src/types/generated/")]
pub struct TurnCommand {
    pub command: String,
    pub success: bool,
    pub is_test: bool,
}

impl TurnCommand {
    pub(crate) fn from_tool_call(name: &str, arguments: &str, success: bool) -> Option<Self> {
        if !matches!(name, "bash" | "shell") {
            return None;
        }
        let command = serde_json::from_str::<serde_json::Value>(arguments)
            .ok()?
            .get("command")?
            .as_str()?
            .trim()
            .to_string();
        if command.is_empty() {
            return None;
        }
        let normalized = command.to_ascii_lowercase();
        let is_test = [
            "cargo test",
            "npm test",
            "npm run test",
            "pnpm test",
            "yarn test",
            "pytest",
            "python -m pytest",
            "go test",
            "mvn test",
            "gradle test",
            "gradlew test",
            "dotnet test",
            "mix test",
            "phpunit",
            "rspec",
            "vitest",
            "jest",
        ]
        .iter()
        .any(|marker| normalized.contains(marker));
        Some(Self {
            command,
            success,
            is_test,
        })
    }
}

/// 一轮成功结束时发送给各客户端的可审计摘要。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../packages/shared-ui/src/types/generated/")]
pub struct TurnSummary {
    pub duration_ms: u64,
    pub rounds: u32,
    pub tool_calls: u32,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub cached_tokens: u32,
    pub files_changed: Vec<String>,
    pub commands: Vec<TurnCommand>,
}

/// Events emitted by the agent during a streaming run.
///
/// TS 侧类型由本枚举生成（ts-rs → packages/shared-ui/src/types/generated/）：
/// 新增变体后跑 `cargo test -p dtcloud-code-core export_bindings` 重新生成，
/// webui/desktop/shared-ui 的消费面按 docs/REMAINING_TECH_DEBT.md §11 流程接线。
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[serde(tag = "type", content = "data")]
#[ts(export, export_to = "../../../packages/shared-ui/src/types/generated/")]
pub enum StreamEvent {
    /// A text delta from the model.
    #[serde(rename = "text")]
    TextDelta(String),
    /// A reasoning/thinking content delta from the model, emitted
    /// separately from [`StreamEvent::TextDelta`] by thinking models
    /// (DeepSeek-R1 / GLM-zhipu / Qwen-thinking / Anthropic Claude
    /// `thinking` block). UIs may optionally surface this in verbose
    /// mode. The agent loop does NOT fold it into the assistant
    /// `text` field persisted to the session — it is a side-channel
    /// for diagnostics only. Mirrors `Chunk::ReasoningDelta`.
    #[serde(rename = "reasoning")]
    ReasoningDelta(String),
    /// A tool call is starting.
    #[serde(rename = "tool_call")]
    ToolCall {
        name: String,
        id: String,
        arguments: String,
    },
    /// A tool call finished.
    #[serde(rename = "tool_result")]
    ToolResult {
        name: String,
        id: String,
        result: String,
        success: bool,
    },
    /// 本轮文件、命令、测试、token 与耗时聚合；紧邻 Done 之前发送。
    #[serde(rename = "turn_summary")]
    TurnSummary(TurnSummary),
    /// The turn is complete.
    #[serde(rename = "done")]
    Done,
    /// An error occurred.
    #[serde(rename = "error")]
    Error(String),
    /// 阶段 45：降级链切换了模型（首选失败 → 备选接管）。
    /// 由 Agent 在 `provider.stream` 建立后、读取降级信息时 emit。
    /// UIs（REPL/serve/TUI）监听此事件并展示黄色提示，让用户知道
    /// "换了模型 + 为什么换"，消除"静默降级"的困惑。
    #[serde(rename = "failover")]
    Failover {
        /// 失败的首选 provider 名。
        from: String,
        /// 接管的备选 provider 名。
        to: String,
        /// 降级原因（ProviderErrorKind 的 snake_case 名，如 "rate_limited"）。
        reason: String,
    },
    /// 阶段 46：能力漏斗路由选中了模型（turn 开始时）。
    /// 由 Agent 在 step==0 路由命中、且 `router_enabled=true` 时 emit。
    /// UIs 可展示灰色/灰色提示"这个任务被路由到了哪个模型"，
    /// 让"自动选模型"这件事可感知。
    #[serde(rename = "routed")]
    Routed {
        /// 路由选中的 provider/model 名。
        to: String,
        /// 任务难度档（trivial/standard/hard，供展示）。
        tier: String,
        /// 是否因附件/上下文门控（如 vision 图片）命中。false = 仅难度/擅长。
        #[serde(default)]
        gate: bool,
    },
    /// 协调器（--planner / Goal Mode）阶段切换标记。Coordinator 在进入
    /// plan / execute 阶段前 emit，headless 宿主（run --output-format）据
    /// 此区分哪个 agent 的 TextDelta 属于"最终结果"（execute 阶段）。
    /// 通道上 planner 与 executor 共用一个 sender，事件靠本标记分段。
    #[serde(rename = "phase")]
    Phase {
        /// 阶段名：plan / execute（后续阶段类型在此扩展）。
        phase: String,
    },
}

#[cfg(test)]
mod turn_status_tests {
    use super::{TurnCommand, TurnStatus};

    #[test]
    fn turn_status_serialization_matches_client_contract() {
        let cases = [
            (TurnStatus::Queued, "\"queued\""),
            (TurnStatus::Running, "\"running\""),
            (TurnStatus::Waiting, "\"waiting\""),
            (TurnStatus::Failed, "\"failed\""),
            (TurnStatus::Cancelled, "\"cancelled\""),
            (TurnStatus::Completed, "\"completed\""),
        ];
        for (status, expected) in cases {
            assert_eq!(serde_json::to_string(&status).unwrap(), expected);
        }
    }

    #[test]
    fn active_and_terminal_sets_do_not_overlap() {
        for status in [
            TurnStatus::Queued,
            TurnStatus::Running,
            TurnStatus::Waiting,
            TurnStatus::Failed,
            TurnStatus::Cancelled,
            TurnStatus::Completed,
        ] {
            assert!(!(status.is_active() && status.is_terminal()));
        }
        assert!(TurnStatus::Running.is_active());
        assert!(TurnStatus::Waiting.is_active());
        assert!(TurnStatus::Failed.is_terminal());
        assert!(TurnStatus::Cancelled.is_terminal());
        assert!(TurnStatus::Completed.is_terminal());
    }

    #[test]
    fn command_summary_classifies_test_commands() {
        let test = TurnCommand::from_tool_call(
            "bash",
            r#"{"command":"cargo test -p dtcloud-code-core"}"#,
            true,
        )
        .unwrap();
        assert!(test.is_test);
        assert!(test.success);

        let build =
            TurnCommand::from_tool_call("bash", r#"{"command":"cargo build --release"}"#, false)
                .unwrap();
        assert!(!build.is_test);
        assert!(!build.success);
        assert!(TurnCommand::from_tool_call("read_file", r#"{"path":"x"}"#, true).is_none());
        assert!(TurnCommand::from_tool_call("shell", r#"{"command":"npm test"}"#, true).is_some());
    }
}

/// Async permission gate: invoked before every tool call. Returns `Ok(())`
/// if the call is permitted, `Err(reason)` to deny it.
///
/// This is an `async_trait` (not a sync `Box<dyn Fn>`) so that interactive
/// hosts — chiefly the TUI — can render an approval modal and await the
/// user's keypress without blocking the tokio runtime. Non-interactive hosts
/// (serve / run / --simple) implement `check` to deny on `Ask` decisions,
/// preserving the prior fail-closed behaviour.
///
/// Stored on the [`Agent`](crate::agent::Agent) as `Option<Arc<dyn PermissionGate>>`
/// so a single shared gate can cover both planner and executor in the
/// Coordinator and be hot-swapped by the TUI's `/mode` command.
#[async_trait::async_trait]
pub trait PermissionGate: Send + Sync {
    /// Decide whether a tool call may proceed.
    async fn check(
        &self,
        tool_name: &str,
        read_only: bool,
        args: &serde_json::Value,
    ) -> std::result::Result<(), String>;
}

/// Agent configuration.
#[derive(Debug, Clone)]
pub struct AgentConfig {
    /// Maximum tool-call rounds (0 = unlimited).
    pub max_steps: u32,
    /// System prompt prepended to every session.
    pub system_prompt: String,
    /// Session ID for persistence (empty = no persistence).
    pub session_id: String,
    /// Maximum nesting depth for the `subagent` tool. 0 = subagent disabled;
    /// 1 = single layer (sub-agent cannot spawn its own sub-agent); N>=2 =
    /// nested up to N levels. The top-level agent runs at depth 0. Default 1
    /// preserves the historical single-layer behaviour.
    pub max_subagent_depth: u32,
    /// 后台子代理并发上限（`subagent bg:true`，15.2b / D-01 §4）。
    /// 0 = 禁用后台子代理。默认 4；daemon 全局上限（16）由 15.3a 状态源统一。
    pub bg_concurrency: u32,
    /// 后台子代理内部再 spawn 后台子代理：默认禁止（D-01 §4 扇出深度 1），
    /// 显式开启时上限 2 层。
    pub allow_nested_bg: bool,
    /// Effective token budget for the active provider (0 = use a 32K defensive
    /// floor). Drives tool-output truncation in `truncate::post_process_tool_results`
    /// — the universal char ceiling is `(ctx/8).min(32K).max(8K)` and the per-turn
    /// budget is `(ctx/4).min(64K).max(4K)`. 0 falls back to 32K so truncation
    /// still protects long sessions when the provider hasn't reported a window
    /// (对标参仓 `DefaultCtx::ctx_window` clamp, mirrors `ProviderConfig.context_window`).
    pub context_window: u32,
    /// Auto mode: after each turn, the agent self-evaluates whether the task is
    /// complete. If not, it continues automatically without waiting for user input.
    /// Model is asked "has the task been fully completed?" and must respond with
    /// yes/no + reasoning. On "no", agent loops back to LLM for another round.
    /// Default false preserves the original step-by-step behaviour.
    pub auto_mode: bool,
    /// Prompt-cache 空闲预热(`[agent].cache_warming`,默认关):turn 结束
    /// 后空闲期间每 4 分钟发一个同前缀、max_tokens=1 的保活请求,把
    /// Anthropic 显式断点(!114)建立的前缀缓存按 0.1× 读价续命。
    /// 有真实成本,详见 agent::cache_warming 模块文档。
    pub cache_warming: bool,
    pub quota: dtcloud_code_config::quota::QuotaConfig,
    /// Guardian（LLM 命令风险审查器）配置；默认关闭。
    pub guardian: dtcloud_code_config::GuardianConfig,
    /// 系统级验证闭环配置（模型结束 turn 前强制跑验证命令并自动修复）。
    pub verify: VerifyConfig,
}

/// 系统级验证闭环（system verify）配置。
///
/// 定义在 `dtcloud_code_config`（`dtcloud-code.toml` 的 `[verify]` 段），
/// 此处 re-export 保持 `types::VerifyConfig` 路径稳定。
pub use dtcloud_code_config::VerifyConfig;

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            max_steps: 0,
            system_prompt: String::from(
                "You are a helpful coding assistant. Use the available tools to accomplish tasks.",
            ),
            session_id: String::new(),
            max_subagent_depth: 1,
            bg_concurrency: 4,
            allow_nested_bg: false,
            context_window: 0,
            auto_mode: false,
            cache_warming: false,
            quota: dtcloud_code_config::quota::QuotaConfig::default(),
            guardian: dtcloud_code_config::GuardianConfig::default(),
            verify: VerifyConfig::default(),
        }
    }
}

/// The agent: drives the provider–tool loop.
pub struct Agent {
    // ─── wiring (8 fields) ───
    pub(crate) provider: Arc<dyn Provider>,
    pub(crate) tool_registry: Arc<Registry>,
    pub(crate) config: AgentConfig,
    pub(crate) session: Session,
    pub(crate) cancel: CancellationToken,
    pub(crate) permission_gate: Option<Arc<dyn PermissionGate>>,
    /// 审批串行化锁：并行 dispatch 下同一 agent 的多个 gate.check（含
    /// 交互式审批等待）必须逐个进行——TUI modal 与 serve 审批请求不允许
    /// 交错。tokio::Mutex 允许 &self 持锁等待，与 execute_tool 的不可变
    /// 借用兼容。
    pub(crate) approval_lock: std::sync::Arc<tokio::sync::Mutex<()>>,
    /// Optional file sandbox: gates every file-touching tool (read and write)
    /// by path before dispatch. Injected via `with_sandbox`.
    pub(crate) sandbox: Option<Arc<dyn FileSandbox>>,
    /// Optional network sandbox: gates every tool that opens an outbound
    /// connection (`web_fetch` / `web_search` via `url`, `bash` via command
    /// sniffing). Injected via `with_network_sandbox`. Mirrors Codex
    /// `NetworkSandboxPolicy` — an independent network axis the file-only
    /// `sandbox` field does not cover.
    pub(crate) network_sandbox: Option<Arc<dyn NetworkSandbox>>,
    // ─── counters (5 fields) ───
    pub(crate) total_prompt_tokens: u32,
    /// Prompt tokens reported by the provider for the MOST RECENT LLM round
    /// only (overwritten each round, never accumulated). Because each round's
    /// `prompt_tokens` already reflects the full current context size, this is
    /// the correct signal for the compaction threshold — using the lifetime
    /// accumulator `total_prompt_tokens` instead would over-count across rounds
    /// and trigger compaction far too early.
    pub(crate) last_prompt_tokens: u32,
    pub(crate) total_completion_tokens: u32,
    /// Prompt tokens served from the provider's prompt cache (DeepSeek
    /// `prompt_cache_hit_tokens`), accumulated across all rounds. Used for
    /// the "X% cached" stat in the post-turn summary line.
    pub(crate) total_cached_tokens: u32,
    /// Number of LLM rounds run across all turns (one provider stream per).
    pub(crate) total_rounds: u32,
    /// Number of agent turns completed（阶段 21）。用于按 N 次 turn 触发一次
    /// 自动校准（`run_auto_calibration`），避免每个 turn 都跑。
    pub(crate) total_turns: u32,
    /// Number of tool calls executed across all turns.
    pub(crate) total_tool_calls: u32,
    // ─── per-turn state (5 fields) ───
    /// Optional per-request model override (the `/model` slash command).
    /// When set, the agent populates `Request.model` with this value so the
    /// provider routes to the chosen model WITHOUT rebuilding/reconnecting
    /// the provider handle. Empty/None = use the provider's configured
    /// default. Models must share the provider's endpoint (same base_url +
    /// api key); switching endpoints still requires a provider rebuild.
    pub(crate) model_override: Option<String>,
    /// 声明式自定义代理的工具子集（`agents.rs` 声明的 `tools` CSV，经
    /// `with_allowed_tools` 注入）。每个 user-message 边界从本字段重灌
    /// `active_skill_acl`（该 ACL 在边界被清，字段级来源才不会被一次性
    /// 设置冲掉）。None = 不限制（继承完整注册表）。
    pub(crate) allowed_tools: Option<Vec<String>>,
    /// Optional per-request reasoning effort (the `/effort` slash command).
    /// When set, the agent populates `Request.reasoning_effort` so the
    /// provider translates it to the appropriate field for that vendor
    /// (`reasoning_effort` for OpenAI-compatible, `thinking.budget_tokens`
    /// for Anthropic). `None` = provider default behaviour.
    pub(crate) reasoning_effort: Option<crate::provider::ReasoningEffort>,
    /// turn 代数:每轮 run 开始时 bump。cache-warming 任务核对代数判断
    /// 「空闲期间没有新 turn」,新 turn(前缀已变)即自灭。
    pub(crate) turn_generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Optional channel to forward stream events (for SSE/web).
    pub(crate) chunk_tx: Option<tokio::sync::mpsc::UnboundedSender<StreamEvent>>,
    /// Git workflow driver: auto-commits each write-tool call so that
    /// `/undo` = `git reset`, `/diff` = `git diff`, and `/changes` =
    /// `git log`. Replaces the old in-process snapshot stack (`undo.rs`).
    pub git_workflow: Option<std::sync::Arc<crate::git_workflow::GitWorkflow>>,
    // ─── tools (3 fields) ───
    /// Provider \& registry for spawning sub-agents (the `subagent` tool).
    pub(crate) subagent_provider: Option<Arc<dyn Provider>>,
    pub(crate) subagent_registry: Option<Arc<Registry>>,
    /// Current sub-agent nesting depth. The top-level agent runs at depth 0;
    /// each `execute_subagent` spawn produces a child whose `subagent_depth`
    /// is `parent.subagent_depth + 1`. Compared against
    /// `config.max_subagent_depth` to bound recursion (qwen-style nested
    /// sub-agents). Defaults to 0; only set on child agents.
    pub(crate) subagent_depth: u32,
    /// 本 Agent 是否由 `subagent bg:true` 产出（嵌套后台默认禁止的判据）。
    pub(crate) is_bg_child: bool,
    /// 本 Agent 的后台子代理注册表（`subagent bg:true` 落点，15.2b）。
    pub(crate) bg_children: Arc<std::sync::Mutex<super::bg_children::BgChildren>>,
    /// Cross-batch tool-call loop guard window. Detects a model emitting the
    /// same `(tool, arguments)` pair across many sequential LLM batches with
    /// no progress between them — the stuck-agent spam pattern. Cleared at
    /// every user-message boundary by `run` so repeats from one turn don't
    /// bleed into the next.
    pub(crate) loop_guard: crate::loop_guard::LoopGuardState,
    // ─── turn guards and policy ───
    /// Per-skill tool ACL whitelist active for the current turn. `None` = no
    /// skill ACL active (all tools permitted per the normal permission gate).
    /// `Some(vec)` = only tools whose canonical family is in `vec` may run
    /// (对标参仓 `turn/runner.rs` `allowed_tools` filter). Set by the run loop
    /// when `use_skill` returns a `<!--skill-acl:...-->` trailer; cleared at
    /// every user-message boundary so the ACL doesn't bleed into the next turn.
    pub(crate) active_skill_acl: Option<Vec<String>>,
    /// Files edited by write-tools during the current turn (edit_file /
    /// write_file / apply_patch / search_replace). Tracked so the run loop can
    /// decide whether the model should verify its changes before declaring
    /// success — mirrors the reference agent `files_edited_this_turn` field.
    /// Cleared at every user-message boundary so edits from one turn don't
    /// bleed into the next.
    pub(crate) files_edited_this_turn: Vec<String>,
    /// 当前 turn 已实际执行的 bash 命令；权限拒绝的调用不会进入此列表。
    pub(crate) commands_executed_this_turn: Vec<TurnCommand>,
    /// Whether a verify prompt has already been injected this turn. Prevents
    /// re-injecting the same nudge on every subsequent LLM round (对标参仓
    /// `discipline_state.verify_injected`). Cleared at every user-message
    /// boundary.
    pub(crate) verify_injected: bool,
    /// 系统级验证闭环状态（每 turn 重置，见 turn.rs 边界清理）：
    /// - `system_verify_rounds`：本轮已执行的系统验证次数（≤ max_rounds）。
    /// - `system_verify_passed`：最近一次系统验证通过，模型可以直接收尾。
    /// - `verify_giveup_injected`：达到轮次上限后已注入"报告失败"指令（只注一次）。
    pub(crate) system_verify_rounds: u32,
    pub(crate) system_verify_passed: bool,
    pub(crate) verify_giveup_injected: bool,
    /// Optional hook executor: gates every tool call (PreToolUse Block/Deny
    /// short-circuits with synthetic ToolResult; PostToolUse fire-and-forget)
    /// and user-message boundary (UserPromptSubmit Block/Inject). 对标参仓
    /// `hook/executor.rs`. None = no hooks configured (no-op, preserves
    /// prior behaviour). Injected via `with_hook_executor`.
    pub(crate) hook_executor: Option<std::sync::Arc<crate::hook::HookExecutor>>,
    /// Stream-side runaway detector: flags a degenerate delta sequence
    /// where a reasoning-model gets stuck emitting the same character
    /// forever, eating tokens until the caller's quota runs out. Cleared
    /// at every user-message boundary and after tool-call delimiters.
    /// 对标参仓 `stream::RunawayDetector`.
    pub(crate) runaway_detector: crate::runaway::RunawayDetector,
    /// Webhook URLs to notify after tool execution. Each entry is a URL
    /// to which a JSON payload is POSTed with tool name, success status,
    /// session id, and timestamp. Configured via `WebhooksConfig` and
    /// injected via `with_webhooks`. Empty = no webhook notifications.
    pub(crate) webhooks: Vec<String>,
    /// Reused `reqwest::Client` for webhook notifications. Constructing a
    /// client per POST would re-build the connection pool / TLS state every
    /// call; caching one here lets N webhooks × M tool calls share a single
    /// pool. Lazily built on first use so agents without webhooks pay nothing.
    pub(crate) webhook_client: once_cell::sync::OnceCell<reqwest::Client>,
    /// Whether an auto-mode self-evaluation prompt has already been injected
    /// this turn. Set when the eval prompt is pushed so the next empty-tool-call
    /// round inspects the model's YES/NO answer instead of re-injecting forever.
    /// Cleared at every user-message boundary (like `verify_injected`).
    pub(crate) auto_eval_injected: bool,
    /// Count of corrective nudges injected this turn after the provider
    /// signalled output truncation (OpenAI `finish_reason=length` /
    /// Anthropic `stop_reason=max_tokens`). Capped at 2; a third truncated
    /// round ends the turn with a tail note instead of another nudge.
    /// Reset at every user-message boundary (like `verify_injected`).
    pub(crate) truncation_retries: u32,
    /// Optional persistent usage log. When `Some`, every `Chunk::Usage` is
    /// appended as one JSON line for later aggregation by `check_quota` and
    /// `/usage`. `None` = quota tracking disabled (existing default). Injected
    /// via `with_quota_log`. The log lives at `~/.dtcloud-code/usage.jsonl` by
    /// default, or anywhere tests choose via `UsageLog::open`.
    pub(crate) quota_log: Option<std::sync::Arc<crate::quota_log::UsageLog>>,
    pub(crate) quota_enforcer: Option<crate::quota_log::QuotaEnforcer>,
    /// Goal token 预算闸门（batch13）：goal turn 的 executor 在每个工具轮次
    /// 边界查一次，软收尾语义见 [`crate::budget::BudgetGate`]。None = 不设
    /// 预算（普通 chat / planner 不挂）。由 coordinator 每个 goal turn 入口
    /// 经 `set_budget_gate` 注入（spent_before 是该 turn 的快照）。
    pub(crate) budget_gate: Option<std::sync::Arc<crate::budget::BudgetGate>>,
    /// Schema 灰度打点（切片 3c，RFC §4.5）：tools_snapshot 每次装配
    /// 请求级目录时追加一行。None = 不打点（测试/未接线路径）。
    pub(crate) schema_log: Option<std::sync::Arc<crate::schema_metrics::SchemaMetricsLog>>,
    /// Captured registry version from the last Request build. Set before each
    /// LLM round so `execute_tool` can detect stale tool calls (a call reaching
    /// a registry that was modified since the model received its schemas).
    pub(crate) captured_registry_version: std::sync::atomic::AtomicU64,
    /// Managed output config (threshold, output directory). When a tool's
    /// output exceeds `retention_threshold_bytes`, the full content is saved
    /// to disk and only a summary is sent inline to the LLM.
    pub(crate) output_config: OutputConfig,
    /// Model routing config. When enabled, automatically selects the model
    /// based on task type detection from the user's prompt before each turn.
    pub(crate) routing_config: RoutingConfig,
    /// 能力漏斗路由配置（阶段 14）。当 `router_enabled=true` 时，agent turn
    /// 开头走 `capability_router`（vision/tool_use/long_context 硬门控 + 擅长
    /// 打分 + 难度匹配）；否则保留旧的 `model_routing`（plan/code/review 分类）。
    pub(crate) capabilities_config: dtcloud_code_config::CapabilitiesConfig,
    /// 能力漏斗的候选模型能力卡（阶段 14）。由 `provider_setup` 从已配置的
    /// provider 映射到 `preset_capabilities` 后注入。空 Vec 时漏斗退化为
    /// "用当前 provider 默认模型"。
    pub(crate) capability_candidates: Vec<(String, crate::capabilities::ModelCapabilities)>,
    /// 能力数据采集日志（阶段 15）。每个 turn 结束时写一条 CapabilitySample
    /// （任务要求 + 实际结果），供离线校准用。None = 不采集（保持旧行为）。
    pub(crate) capability_log: Option<std::sync::Arc<crate::capability_log::CapabilityLog>>,
    /// 阶段 29：本 turn 期间用户是否手动 /model 切换了模型（校准信号）。
    /// `set_model_override` 置位；`Agent::run` 开头清零，采集层读取填入 sample。
    /// None=本 turn 未采集（capability_log 未配置），不填入 sample。
    pub(crate) user_overrode_model: bool,
    /// 阶段 34：上一 turn 的 prompt（用于判断本 turn 是否 Retry——prompt 高度相似）。
    /// `run_turn_core` 开头对比 last_prompt 判断 user_followup，结束后更新。
    pub(crate) last_prompt: Option<String>,
    /// MCP 按需披露目录。Some 时 MCP 工具不进 registry，改为目录折叠：
    /// 请求装配追加 `enabled_schemas()`，dispatch 查找回落 `lookup()`。
    /// None = MCP 工具全量注册进 registry（旧行为）。由装配层通过
    /// `with_mcp_disclosure` 注入。
    pub(crate) mcp_disclosure: Option<std::sync::Arc<crate::mcp_disclosure::McpDisclosure>>,
}

impl Agent {
    /// Set the managed output configuration. When a tool's output exceeds
    /// `output.retention_threshold_bytes`, the full content is written to
    /// `<output_dir>/<session>/<call_id>.txt` and only a summary (head +
    /// stats + path) is sent to the LLM inline.
    pub fn with_output_config(mut self, output: OutputConfig) -> Self {
        self.output_config = output;
        self
    }

    /// Enable model routing with the given config. When enabled, the agent
    /// automatically selects the appropriate model based on task type detected
    /// from the user's prompt before each turn.
    pub fn with_routing(mut self, routing: RoutingConfig) -> Self {
        self.routing_config = routing;
        self
    }

    /// 启用能力漏斗路由（阶段 14）。当 `capabilities.router_enabled=true` 时，
    /// agent turn 开头走 `capability_router`（vision/tool_use/long_context 硬门控
    /// 加擅长打分加难度匹配），替代旧的 `model_routing`。
    /// 需配合 `with_capability_candidates` 提供候选模型能力卡。
    pub fn with_capabilities(mut self, caps: dtcloud_code_config::CapabilitiesConfig) -> Self {
        self.capabilities_config = caps;
        self
    }

    /// 注入能力漏斗的候选模型能力卡（阶段 14）。`provider_setup` 从已配置的
    /// provider 映射到 `preset_capabilities` 后调用此方法。空 Vec 时漏斗退化为
    /// "用当前 provider 默认模型"（保持旧行为）。
    pub fn with_capability_candidates(
        mut self,
        candidates: Vec<(String, crate::capabilities::ModelCapabilities)>,
    ) -> Self {
        self.capability_candidates = candidates;
        self
    }

    /// 注入能力数据采集日志（阶段 15）。设置后，每个 turn 结束时写一条
    /// `CapabilitySample`（任务要求 + 实际结果）到 `capability_log.jsonl`，
    /// 供离线校准用。None/未调用 = 不采集（保持旧行为）。
    pub fn with_capability_log(
        mut self,
        log: std::sync::Arc<crate::capability_log::CapabilityLog>,
    ) -> Self {
        self.capability_log = Some(log);
        self
    }

    /// 注入 MCP 按需披露目录。Some 时 MCP 工具的 schema 不随 registry
    /// 全量注入，而是模型经 `mcp_tools` search/enable 后由请求装配追加；
    /// dispatch 对未启用的 MCP 工具返回引导错误。
    pub fn with_mcp_disclosure(
        mut self,
        disclosure: std::sync::Arc<crate::mcp_disclosure::McpDisclosure>,
    ) -> Self {
        self.mcp_disclosure = Some(disclosure);
        self
    }

    /// 读取 MCP 披露目录句柄（装配测试断言用）。
    #[must_use]
    /// 当前轮请求的工具快照(registry schemas + 已启用 MCP 披露 schema)。
    /// turn 装配与 cache-warming 共用——预热请求必须与真实请求逐字节同
    /// 前缀,否则预热自身 miss 反而付 1.25× 写入溢价。
    pub(crate) fn tools_snapshot(&self) -> std::sync::Arc<Vec<crate::provider::ToolSchema>> {
        let snapshot = match &self.mcp_disclosure {
            Some(disclosure) if disclosure.enabled_count() > 0 => {
                let mut merged = (*self.tool_registry.schemas()).clone();
                merged.extend(disclosure.enabled_schemas());
                std::sync::Arc::new(merged)
            }
            _ => self.tool_registry.schemas(),
        };
        // 切片 3c 灰度打点（RFC §4.5）：schema 字节数/工具数/启用面，
        // jsonl 仿 quota_log。仅在装配层接入时产生开销。
        if let Some(log) = &self.schema_log {
            let bytes = serde_json::to_vec(snapshot.as_ref())
                .map(|v| v.len())
                .unwrap_or(0);
            let mcp = self
                .mcp_disclosure
                .as_ref()
                .map(|d| d.enabled_count())
                .unwrap_or(0);
            log.record(snapshot.len(), bytes, mcp);
        }
        snapshot
    }

    pub fn mcp_disclosure_arc(
        &self,
    ) -> Option<std::sync::Arc<crate::mcp_disclosure::McpDisclosure>> {
        self.mcp_disclosure.clone()
    }

    /// 阶段 28：读取 provider 的降级计数快照。
    ///
    /// provider 实际是 FallbackProvider 时返回它的 `failed_over_count`；
    /// 普通 provider（非降级链）返回 0。采集层在 turn 前后读差值，
    /// 判断本 turn 是否发生了降级，填入 `CapabilityOutcome.failed_over`。
    #[must_use]
    pub fn failed_over_snapshot(&self) -> u64 {
        // provider 是 Arc<dyn Provider>，需要 downcast 到 FallbackProvider。
        // 用 Any 的非典型方案：直接用 provider.name() 和 any 来判断不现实——
        // 改用 Provider trait 之外的机制。这里走 type_name 粗判 + try_downcast。
        // Rust 没有直接 trait object downcast（需要 'static + Any），但
        // FallbackProvider 是具体类型，Arc<dyn Provider> 无法直接 downcast。
        //
        // 替代方案：给 Provider trait 加一个 `failed_over_count` 默认方法
        // （返回 0），FallbackProvider 覆盖它。这样无需 downcast。
        self.provider.failed_over_count()
    }
}
