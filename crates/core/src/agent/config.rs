//! Agent 构造期 builder（`with_*`）与运行期 accessor（getter / `set_*`）方法。
//!
//! 从 `mod.rs` 拆出：这些方法只读写 `Agent` 字段，不参与核心 turn 循环逻辑。

use super::factory;
use super::types::{AgentConfig, PermissionGate, StreamEvent};
use super::Agent;
use crate::network::NetworkSandbox;
use crate::provider::Provider;
use crate::sandbox::FileSandbox;
use crate::session::Session;
use crate::tool::Registry;
use std::sync::Arc;

impl Agent {
    /// Attach a persistent usage log. From this point every `Chunk::Usage`
    /// emitted by a provider is appended as one JSON line to `log.path()` so
    /// later aggregation (`check_quota`, `/usage`) can read it. Uses the
    /// `append_quiet` path internally — quota logging never blocks an LLM call
    /// even when the log write fails (it just emits a `warn!`). Chainable.
    #[must_use]
    pub fn with_quota_log(mut self, log: std::sync::Arc<crate::quota_log::UsageLog>) -> Self {
        self.quota_enforcer = Some(crate::quota_log::QuotaEnforcer::new(
            self.config.quota.clone(),
            (*log).clone(),
            self.provider.short_alias(),
        ));
        self.quota_log = Some(log);
        self
    }

    /// 换/摘 goal token 预算闸门（batch13）。运行期方法而非 builder：goal
    /// turn 的 `spent_before` 快照每个 turn 都不同，由 coordinator 在 turn
    /// 入口注入；`None` 摘除（非 goal 路径不查）。
    pub fn set_budget_gate(&mut self, gate: Option<std::sync::Arc<crate::budget::BudgetGate>>) {
        self.budget_gate = gate;
    }

    /// Attach a hook executor (gates every tool call + user-message boundary).
    /// Mirrors `with_permission_gate` / `with_sandbox` pattern. 对标参仓
    /// `hook/executor.rs`. None = no hooks (no-op).
    #[must_use]
    pub fn with_hook_executor(
        mut self,
        executor: Option<std::sync::Arc<crate::hook::HookExecutor>>,
    ) -> Self {
        self.hook_executor = executor;
        self
    }

    /// Attach webhook URLs for tool execution notifications.
    /// After each tool completes, a JSON payload is POSTed to each URL.
    /// Empty vec = no notifications (default).
    #[must_use]
    pub fn with_webhooks(mut self, webhooks: Vec<String>) -> Self {
        self.webhooks = webhooks;
        self
    }

    /// Attach provider/registry so the agent can spawn sub-agents.
    pub fn with_subagent_capability(
        mut self,
        provider: Arc<dyn Provider>,
        registry: Arc<Registry>,
    ) -> Self {
        self.subagent_provider = Some(provider);
        self.subagent_registry = Some(registry);
        self
    }

    /// Attach a git workflow driver for auto-commit + `/undo` / `/diff`.
    pub fn with_git_workflow(
        mut self,
        wf: std::sync::Arc<crate::git_workflow::GitWorkflow>,
    ) -> Self {
        self.git_workflow = Some(wf);
        self
    }

    /// Set or clear the git workflow driver in-place.
    pub fn set_git_workflow(
        &mut self,
        wf: Option<std::sync::Arc<crate::git_workflow::GitWorkflow>>,
    ) {
        self.git_workflow = wf;
    }

    /// Create an agent with a restored session.
    pub fn with_session(
        provider: Arc<dyn Provider>,
        tool_registry: Arc<Registry>,
        config: AgentConfig,
        session: Session,
    ) -> Self {
        factory::empty_state(provider, tool_registry, config, session)
    }

    /// Set a permission gate.
    #[must_use]
    pub fn with_permission_gate(mut self, gate: Arc<dyn PermissionGate>) -> Self {
        self.permission_gate = Some(gate);
        self
    }

    /// Set a permission gate that is already shared via `Arc`, or clear it
    /// (`None`). Used by callers that need one gate to cover several agents
    /// (e.g. the Coordinator applies the same gate to both planner and
    /// executor) — symmetric with `with_sandbox(Option<…>)`.
    #[must_use]
    pub fn with_permission_gate_arc(mut self, gate: Option<Arc<dyn PermissionGate>>) -> Self {
        self.permission_gate = gate;
        self
    }

    /// Set a file sandbox. When present, every file-touching tool is checked
    /// by path (writes via `check_write`, reads via `check_read`) before
    /// dispatch. `None` disables sandboxing (back-comat with existing callers).
    #[must_use]
    pub fn with_sandbox(mut self, sandbox: Option<Arc<dyn FileSandbox>>) -> Self {
        self.sandbox = sandbox;
        self
    }

    /// Set a network sandbox. When present, every tool that can open an
    /// outbound connection (`web_fetch` / `web_search` via `url`, `bash` via
    /// command sniffing) is checked before dispatch. `None` disables network
    /// gating (back-compat: egress unrestricted, as before this axis existed).
    #[must_use]
    pub fn with_network_sandbox(mut self, sandbox: Option<Arc<dyn NetworkSandbox>>) -> Self {
        self.network_sandbox = sandbox;
        self
    }

    /// Set a channel to forward stream events (for SSE/web).
    #[must_use]
    pub fn with_chunk_sender(
        mut self,
        tx: tokio::sync::mpsc::UnboundedSender<StreamEvent>,
    ) -> Self {
        self.chunk_tx = Some(tx);
        self
    }

    /// Get the current permission gate (if any), for temporary save/restore.
    #[must_use]
    pub fn permission_gate_arc(&self) -> Option<Arc<dyn PermissionGate>> {
        self.permission_gate.clone()
    }

    /// Get the current file sandbox (if any). Symmetric with
    /// [`Self::permission_gate_arc`]; primarily used by assembly tests to
    /// assert an entry point wired the sandbox.
    #[must_use]
    pub fn sandbox_arc(&self) -> Option<Arc<dyn FileSandbox>> {
        self.sandbox.clone()
    }

    /// Get the current network sandbox (if any). See [`Self::sandbox_arc`].
    #[must_use]
    pub fn network_sandbox_arc(&self) -> Option<Arc<dyn NetworkSandbox>> {
        self.network_sandbox.clone()
    }

    /// Set or clear the permission gate in-place (no ownership transfer).
    pub fn set_permission_gate(&mut self, gate: Option<Arc<dyn PermissionGate>>) {
        self.permission_gate = gate;
    }

    /// Set or clear the file sandbox in-place (no ownership transfer).
    /// Symmetric with `set_permission_gate`; used by the runtime `/mode`
    /// hot-switch to rebuild the sandbox when the preset changes.
    pub fn set_sandbox(&mut self, sandbox: Option<Arc<dyn FileSandbox>>) {
        self.sandbox = sandbox;
    }

    /// Set or clear the network sandbox in-place (no ownership transfer).
    /// Symmetric with `set_sandbox`; used by the runtime `/mode` hot-switch to
    /// rebuild the network policy when the preset changes (e.g. `/mode plan`
    /// disables egress).
    pub fn set_network_sandbox(&mut self, sandbox: Option<Arc<dyn NetworkSandbox>>) {
        self.network_sandbox = sandbox;
    }

    /// Get the current per-request model override (set via `/model`), or
    /// `None` if the agent uses the provider's configured default.
    #[must_use]
    pub fn model_override(&self) -> Option<&str> {
        self.model_override.as_deref()
    }

    /// 当前请求实际使用的模型标识。
    #[must_use]
    pub fn effective_model(&self) -> &str {
        self.model_override
            .as_deref()
            .unwrap_or_else(|| self.provider.model())
    }

    /// Set or clear the per-request model override. Used by the `/model`
    /// slash command to route requests to a different model on the same
    /// provider endpoint WITHOUT rebuilding the provider handle. The model
    /// string must be accepted by the provider's endpoint (same base_url +
    /// api key). Pass `None` to revert to the provider default.
    pub fn set_model_override(&mut self, model: Option<String>) {
        self.model_override = model.filter(|m| !m.is_empty());
        // 阶段 29：标记本 turn 用户手动切换了模型（校准信号）。
        // Agent::run 开头清零，采集层读取此标志填入 sample.user_overrode_model。
        self.user_overrode_model = true;
    }

    /// Set the model override from a **declared** source (声明式自定义代理的
    /// `model` frontmatter、task-run v2 payload 的 `agent.model`)。与
    /// [`Self::set_model_override`] 的差别：这不是用户动作，不置位
    /// `user_overrode_model` 校准信号——与 inline 子代理直接写
    /// `model_override` 的既有语义一致。
    pub fn set_declared_model_override(&mut self, model: Option<String>) {
        self.model_override = model.filter(|m| !m.is_empty());
    }

    /// 取消全部运行中的后台子代理（父取消联动的宿主入口；`Agent::run` 的
    /// select 之外，宿主退出/repl 关闭时调用）。返回取消数量。
    pub fn cancel_bg_children(&self) -> usize {
        self.bg_children
            .lock()
            .map(|mut reg| reg.cancel_all())
            .unwrap_or(0)
    }

    /// 取消并等待全部后台子代理收敛（优雅退出；锁内只取消+取句柄，
    /// await 在锁外）。
    pub async fn shutdown_bg_children(&self) {
        let handles: Vec<tokio::task::JoinHandle<()>> = self
            .bg_children
            .lock()
            .map(|mut reg| {
                reg.cancel_all();
                reg.take_handles()
            })
            .unwrap_or_default();
        for handle in handles {
            let _ = handle.await;
        }
    }

    /// 后台子代理清单快照（15.3a 状态源统一前的只读面）。
    pub fn bg_children_snapshot(&self) -> Vec<(String, String, String)> {
        self.bg_children
            .lock()
            .map(|reg| {
                reg.list()
                    .iter()
                    .map(|c| {
                        (
                            c.id.clone(),
                            format!("{:?}", c.status),
                            c.result.clone().unwrap_or_default(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Set the agent-level tool whitelist (声明式自定义代理的 `tools` 子集，
    /// `crates/core/src/agents.rs`). 每个 user-message 边界从本字段重灌
    /// `active_skill_acl`（边界会清 ACL，字段级来源保证跨 turn 持续生效）；
    /// 强制复用 `pre_admit_tool_call` 的既有白名单路径。`None` = 不限制。
    pub fn with_allowed_tools(mut self, tools: Option<Vec<String>>) -> Self {
        self.allowed_tools = tools.filter(|list| !list.is_empty());
        self
    }

    /// Swap the active provider at runtime. Used by the `/agent` slash
    /// command's per-agent provider isolation (对标 OpenCode `Info.model.providerID`):
    /// switching identity may pin a different provider entry (e.g.
    /// DeepSeek→Claude requires a real provider rebuild because the crate
    /// route differs — `provider-openai` vs `provider-claude`). The caller
    /// builds the new `Arc<dyn Provider>` from config via `new_provider`
    /// and hands it here; the next `run` round will stream from it.
    /// `model_override` is reset to `None` on swap (the new provider has
    /// its own configured default model; a stale override from the prior
    /// provider would be meaningless or rejected by the new endpoint).
    pub fn set_provider(&mut self, provider: Arc<dyn Provider>) {
        self.provider = provider;
        self.model_override = None;
    }

    /// Get the active provider handle (for diagnostics or subagent spawn).
    #[must_use]
    pub fn provider(&self) -> &Arc<dyn Provider> {
        &self.provider
    }

    /// Get the attached persistent usage log, if any. Diagnostic / test
    /// accessor — most callers do not need this.
    #[must_use]
    pub fn quota_log(&self) -> Option<&std::sync::Arc<crate::quota_log::UsageLog>> {
        self.quota_log.as_ref()
    }

    /// Attach the schema-metrics log (slice 3c telemetry, RFC §4.5).
    pub fn with_schema_log(
        mut self,
        log: std::sync::Arc<crate::schema_metrics::SchemaMetricsLog>,
    ) -> Self {
        self.schema_log = Some(log);
        self
    }

    /// Get a reference to this agent's quota configuration. Mirrors
    /// [`Self::quota_log`] — a read-only diagnostic / test accessor so callers
    /// (e.g. the TUI's `/bg` and `/distill` spawn sites) can verify that a
    /// propagated `QuotaConfig` survives construction. C3 fix added this so
    /// the propagation is testable from outside the `core` crate.
    #[must_use]
    pub fn quota_config(&self) -> &dtcloud_code_config::quota::QuotaConfig {
        &self.config.quota
    }

    /// Get the current reasoning-effort hint (set via `/effort`), or `None`.
    #[must_use]
    pub fn reasoning_effort(&self) -> Option<crate::provider::ReasoningEffort> {
        self.reasoning_effort
    }

    /// Set or clear the per-request reasoning-effort hint. Used by the
    /// `/effort` slash command. `None` reverts to the provider default.
    pub fn set_reasoning_effort(&mut self, effort: Option<crate::provider::ReasoningEffort>) {
        self.reasoning_effort = effort;
    }

    /// Activate a per-skill tool ACL whitelist for the current turn. `None`
    /// clears it (all tools permitted). The run loop sets this from the
    /// `use_skill` tool's `<!--skill-acl:...-->` trailer and enforces it
    /// before every `execute_tool` dispatch (对标参仓 `turn/runner.rs`
    /// `allowed_tools` filter). Cleared at every user-message boundary.
    pub fn set_active_skill_acl(&mut self, acl: Option<Vec<String>>) {
        self.active_skill_acl = acl;
    }

    /// Clear the active per-skill tool ACL. Equivalent to
    /// `set_active_skill_acl(None)`.
    pub fn clear_active_skill_acl(&mut self) {
        self.active_skill_acl = None;
    }

    /// The active per-skill tool ACL whitelist, or `None` when no skill ACL
    /// is active for this turn.
    #[must_use]
    pub fn active_skill_acl(&self) -> Option<&Vec<String>> {
        self.active_skill_acl.as_ref()
    }
}
