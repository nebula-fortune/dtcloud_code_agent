//! `Agent` struct construction factory.
//!
//! Centralizes the ~30-field default state so adding a new field doesn't
//! require touching every constructor site (previously: `new` and
//! `with_session` had duplicated literal `Self { … }` blocks that drifted
//! on every new field). Both constructors now call `empty_state()` and
//! override only what differs.

use super::types::Agent;
use crate::session::Session;

/// Build an `Agent` with every field set to its "no-op / default" value.
///
/// Fields that need a runtime-computed default (cancellation token, runaway
/// detector, hook executor) are also initialised here so the two public
/// constructors (`Agent::new` and `Agent::with_session`) stay in lock-step.
pub(crate) fn empty_state(
    provider: std::sync::Arc<dyn crate::provider::Provider>,
    tool_registry: std::sync::Arc<crate::tool::Registry>,
    config: super::types::AgentConfig,
    session: Session,
) -> Agent {
    // session_id 不再导出到进程级 env var（并发 agent 会互相覆盖）；
    // 所有读取方（todowrite / skills resolve）都走 `SESSION_ID`
    // task_local（`Agent::run` 及 3 处 /skill handler 均已纳入作用域）。
    // Capture the original project root so dtcloud_addons_ai_dir() can
    // find the user's addons_ai/ even after the agent changes cwd.
    if let Ok(cwd) = std::env::current_dir() {
        std::env::set_var("DTCLOUD_CODE_PROJECT_ROOT", cwd);
    }
    // Initialise the global message batcher on first agent construction.
    // Idempotent — repeated calls across many agents in serve/feishu/chat
    // are no-ops. Spawns one background task per process, lifetime tied
    // to the runtime.
    super::batcher::init();
    Agent {
        // wiring
        provider,
        tool_registry,
        config,
        session,
        cancel: tokio_util::sync::CancellationToken::new(),
        permission_gate: None,
        approval_lock: std::sync::Arc::new(tokio::sync::Mutex::new(())),
        sandbox: None,
        network_sandbox: None,
        // counters
        total_prompt_tokens: 0,
        last_prompt_tokens: 0,
        total_completion_tokens: 0,
        total_cached_tokens: 0,
        total_rounds: 0,
        total_turns: 0,
        total_tool_calls: 0,
        // per-turn state
        model_override: None,
        allowed_tools: None,
        reasoning_effort: None,
        turn_generation: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        chunk_tx: None,
        git_workflow: None,
        // tools
        subagent_provider: None,
        subagent_registry: None,
        subagent_depth: 0,
        is_bg_child: false,
        bg_children: std::sync::Arc::new(std::sync::Mutex::new(
            super::bg_children::BgChildren::new(),
        )),
        loop_guard: crate::loop_guard::LoopGuardState::default(),
        // turn guards / policy
        active_skill_acl: None,
        files_edited_this_turn: Vec::new(),
        commands_executed_this_turn: Vec::new(),
        verify_injected: false,
        system_verify_rounds: 0,
        system_verify_passed: false,
        verify_giveup_injected: false,
        hook_executor: crate::hook::load_default_executor(),
        runaway_detector: crate::runaway::RunawayDetector::with_default_threshold(),
        webhooks: Vec::new(),
        webhook_client: once_cell::sync::OnceCell::new(),
        auto_eval_injected: false,
        truncation_retries: 0,
        // quota
        quota_log: None,
        schema_log: None,
        quota_enforcer: None,
        budget_gate: None,
        // stale-rejection: captured when building the provider Request
        captured_registry_version: std::sync::atomic::AtomicU64::new(0),
        // managed output: save large tool results to disk
        output_config: dtcloud_code_config::OutputConfig::default(),
        // model routing: auto-select model by task type
        routing_config: dtcloud_code_config::RoutingConfig::default(),
        // 能力漏斗路由（阶段 14）：默认关闭，保持旧的 model_routing 行为
        capabilities_config: dtcloud_code_config::CapabilitiesConfig::default(),
        // 候选能力卡：空 Vec，由 provider_setup 注入
        capability_candidates: Vec::new(),
        // 能力数据采集日志（阶段 15）：默认不采集
        capability_log: None,
        // 阶段 29：用户手动 /model 切换标志，turn 边界清零
        user_overrode_model: false,
        // 阶段 34：上一 turn 的 prompt，用于判断 Retry
        last_prompt: None,
        // MCP 按需披露目录：默认不挂（MCP 工具全量注册的旧行为）
        mcp_disclosure: None,
    }
}
