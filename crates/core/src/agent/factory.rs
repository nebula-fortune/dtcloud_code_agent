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
    // Export session ID for tools (e.g. todowrite) that need it via env var.
    // The Agent runs inside the `SESSION_ID` task_local scope, but the env
    // var is the legacy path that /skill and other non-run callers read;
    // kept in sync so both paths agree.
    if !config.session_id.is_empty() {
        std::env::set_var("DTCLOUD_CODE_SESSION_ID", &config.session_id);
    }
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
        sandbox: None,
        network_sandbox: None,
        // counters
        total_prompt_tokens: 0,
        total_completion_tokens: 0,
        total_cached_tokens: 0,
        total_rounds: 0,
        total_tool_calls: 0,
        // per-turn state
        model_override: None,
        reasoning_effort: None,
        chunk_tx: None,
        git_workflow: None,
        // tools
        subagent_provider: None,
        subagent_registry: None,
        subagent_depth: 0,
        loop_guard: crate::loop_guard::LoopGuardState::default(),
        // turn guards / policy
        active_skill_acl: None,
        files_edited_this_turn: Vec::new(),
        verify_injected: false,
        hook_executor: None,
        runaway_detector: crate::runaway::RunawayDetector::with_default_threshold(),
        webhooks: Vec::new(),
        webhook_client: once_cell::sync::OnceCell::new(),
        auto_eval_injected: false,
        // quota
        quota_log: None,
        quota_enforcer: None,
        // stale-rejection: captured when building the provider Request
        captured_registry_version: std::sync::atomic::AtomicU64::new(0),
        // managed output: save large tool results to disk
        output_config: dtcloud_code_config::OutputConfig::default(),
        // model routing: auto-select model by task type
        routing_config: dtcloud_code_config::RoutingConfig::default(),
    }
}
