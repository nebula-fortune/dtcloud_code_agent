//! Chat command: interactive multi-turn conversation.

use crate::commands::editor::edit_with_external_editor;
use std::io::{self, BufRead, Write};
use std::sync::Arc;

mod handlers;

pub use handlers::{handle_slash_command, SlashCommandResult};
pub(crate) mod attach_repl;

use dtcloud_code_core::error::Result as CoreResult;
use dtcloud_code_core::session_manager::{AgentFactory, SessionManager};

/// Builds a fully-configured REPL agent per session_id (replicates today's
/// `chat()` assembly, incl. git_workflow which serve/feishu factories omit).
pub struct ChatAgentFactory {
    pub provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub config: Arc<dtcloud_code_config::Config>,
    pub system_prompt: String,
    pub yolo: bool,
    pub max_steps: u32,
    pub max_subagent_depth: u32,
    pub context_window: u32,
    pub auto_mode: bool,
    /// Shared usage log handle. Attached via `with_quota_log` so every
    /// `Chunk::Usage` from the provider is appended to
    /// `~/.dtcloud-code/usage.jsonl`. The same handle is also passed to the
    /// `CheckQuota` tool in `setup_provider_and_registry`; sharing keeps the
    /// tool reads and the agent writes hitting the same file.
    pub quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    /// 能力漏斗候选能力卡（阶段 20）。空 Vec 时漏斗退化为用默认 provider。
    pub capability_candidates: Vec<(String, dtcloud_code_core::capabilities::ModelCapabilities)>,
    /// 能力数据采集日志（阶段 20）。None = 不采集。
    pub capability_log: Option<Arc<dtcloud_code_core::capability_log::CapabilityLog>>,
    /// MCP 按需披露目录（[mcp].on_demand 折叠生效时 Some）。
    pub mcp_disclosure: Option<Arc<dtcloud_code_core::mcp_disclosure::McpDisclosure>>,
    /// Code Mode 句柄（透传给 AgentAssembly，注入嵌套调用权限闸）。
    pub codemode: Option<dtcloud_code_tool_codemode::CodeModeHandle>,
}

impl AgentFactory for ChatAgentFactory {
    fn build(&self, session_id: &str) -> CoreResult<dtcloud_code_core::agent::Agent> {
        let agent_config = dtcloud_code_core::agent::AgentConfig {
            bg_concurrency: self.config.agent.bg_concurrency,
            allow_nested_bg: self.config.agent.allow_nested_bg,
            max_steps: self.max_steps,
            system_prompt: self.system_prompt.clone(),
            session_id: session_id.to_string(),
            max_subagent_depth: self.max_subagent_depth,
            context_window: self.context_window,
            auto_mode: self.auto_mode,
            cache_warming: self.config.agent.cache_warming,
            quota: self.config.quota.clone(),
            guardian: self.config.guardian.clone(),
            verify: self.config.verify.clone(),
        };
        let agent = super::assemble_agent(
            self.provider.clone(),
            self.registry.clone(),
            agent_config,
            super::AgentAssembly {
                yolo: self.yolo,
                subagent_capability: true,
                // Attach the shared usage log so `Chunk::Usage` is appended on
                // every stream. `setup_provider_and_registry` builds the same
                // handle, so `/dev/null` fallback is already applied if HOME
                // is unset.
                quota_log: Some(Arc::clone(&self.quota_log)),
                // 阶段 20：注入能力漏斗候选 + 采集日志 + 能力路由配置，
                // 让 turn 级路由/采集真正生效。
                capability_candidates: self.capability_candidates.clone(),
                capability_log: self.capability_log.clone(),
                mcp_disclosure: self.mcp_disclosure.clone(),
                codemode: self.codemode.clone(),
                capabilities: true,
                git_workflow: true,
                ..super::AgentAssembly::new(&self.config)
            },
        );
        Ok(agent)
    }
}

/// REPL state: a per-session pool + the current foreground session id.
pub struct ReplState {
    pub manager: Arc<SessionManager>,
    pub current_sid: Arc<tokio::sync::Mutex<String>>,
    /// Cheap-cloned config; used by `/usage` to read `[quota.*]`.
    pub config: Arc<dtcloud_code_config::Config>,
    /// Loop state for `/loop` command (repeating task mode).
    pub loop_state: Arc<dtcloud_code_core::loop_mode::LoopHandle>,
}

impl ReplState {
    /// The foreground agent (routed by current_sid; built+revived on first use).
    pub async fn fg_agent(
        &self,
    ) -> CoreResult<Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>> {
        let sid = self.current_sid.lock().await.clone();
        self.manager.get_or_create(&sid).await
    }
    /// Switch foreground to an existing session id (/resume).
    pub async fn set_foreground(&self, id: &str) {
        *self.current_sid.lock().await = id.to_string();
    }
}

/// 校验要恢复的会话 id 是否存在；不存在则给出友好错误。
fn ensure_session_exists(id: &str) -> anyhow::Result<()> {
    let exists = dtcloud_code_core::session_store::list_sessions()?
        .iter()
        .any(|s| s.id == id);
    if !exists {
        anyhow::bail!(
            "找不到会话 \x1b[33m{id}\x1b[0m。会话 id 可在启动横幅或 TUI 的 /sessions 中查看。"
        );
    }
    Ok(())
}

struct SessionManagerConfig {
    provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    registry: Arc<dtcloud_code_core::tool::Registry>,
    config: Arc<dtcloud_code_config::Config>,
    system_prompt: String,
    yolo: bool,
    max_steps: Option<u32>,
    auto: bool,
    quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    /// 阶段 20：候选能力卡 + 采集日志（透传给 ChatAgentFactory）。
    capability_candidates: Vec<(String, dtcloud_code_core::capabilities::ModelCapabilities)>,
    capability_log: Option<Arc<dtcloud_code_core::capability_log::CapabilityLog>>,
    /// MCP 按需披露目录（[mcp].on_demand 折叠生效时 Some）。
    mcp_disclosure: Option<Arc<dtcloud_code_core::mcp_disclosure::McpDisclosure>>,
    codemode: Option<dtcloud_code_tool_codemode::CodeModeHandle>,
    /// 有效上下文窗口（`setup.effective_context_window`）：显式配置优先，
    /// 否则激活 provider 的窗口。驱动 auto-compaction。
    context_window: u32,
}

fn build_session_manager(options: SessionManagerConfig) -> SessionManager {
    let SessionManagerConfig {
        provider,
        registry,
        config,
        system_prompt,
        yolo,
        max_steps,
        auto,
        quota_log,
        capability_candidates,
        capability_log,
        mcp_disclosure,
        codemode,
        context_window,
    } = options;
    let factory = Arc::new(ChatAgentFactory {
        provider,
        registry,
        config: Arc::clone(&config),
        system_prompt,
        yolo,
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window,
        auto_mode: auto || config.agent.auto_mode,
        quota_log,
        capability_candidates,
        capability_log,
        mcp_disclosure,
        codemode,
    });
    SessionManager::with_max_sessions(factory, 32)
}

/// Run an interactive chat loop.
pub async fn chat(
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
    auto: bool,
    resume: Option<&str>,
    daemon: bool,
) -> anyhow::Result<()> {
    // M3 attach（RFC §D3）：`chat --daemon` 不建本地 Agent——turn 经 IPC 走
    // daemon 的 /api/chat/stream（SSE），/bg 走 /daemon/bg。必须先于
    // ensure_providers_or_guide：attach 模式不需要本地 provider 配置。
    if daemon {
        let client = super::attach::AttachClient;
        if !client.daemon_running().await {
            anyhow::bail!(
                "attach 模式需要常驻 daemon：请先运行 `dtcode daemon start`（或去掉 --daemon 用本地模式）"
            );
        }
        return attach_repl::run_repl_attached(client).await;
    }

    // Load config; if no API key is configured and we're on a TTY, guide the
    // user through entering one instead of bailing.
    let config = crate::commands::ensure_providers_or_guide(model_override)?;

    // Shared agent prelude (see `commands::setup_provider_and_registry`).
    let setup =
        super::setup_provider_and_registry(&config, dtcloud_code_core::remote::active_target())
            .await?;
    let provider = setup.provider;
    let registry = setup.registry;
    let provider_entry = setup.provider_entry;
    let quota_log = setup.quota_log;
    let config = Arc::new(config);

    // System prompt (vision notice + DTCloud context) — built once, shared by
    // every session's agent via the factory.
    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    // 长期记忆注入（G1）：MEMORY 摘要 + 最近条目拼进 system 上下文。
    // 打开 SQLite 与 legacy 目录迁移都是同步 IO，放到阻塞线程执行，避免
    // 卡住 tokio runtime（与下方 dtcloud context 的 spawn_blocking 一致）。
    if let Some(mem_ctx) = tokio::task::spawn_blocking(super::memory_injection_block)
        .await
        .ok()
        .flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&mem_ctx);
    }
    let vision_notice = super::build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }
    if let Some(ctx) =
        tokio::task::spawn_blocking(dtcloud_code_core::dtcloud::build_dtcloud_context)
            .await
            .ok()
            .flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }
    // dt_frame 上下文按当前工作区判定（业务代码写在工作区检出的 crates/dtadmin 内）。
    if let Some(ctx) =
        tokio::task::spawn_blocking(dtcloud_code_core::dtframe::build_dtframe_context)
            .await
            .ok()
            .flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }

    let manager = build_session_manager(SessionManagerConfig {
        provider: provider.clone(),
        registry: registry.clone(),
        config: Arc::clone(&config),
        system_prompt,
        yolo,
        max_steps,
        auto,
        quota_log: Arc::clone(&quota_log),
        capability_candidates: setup.capability_candidates.clone(),
        capability_log: setup.capability_log.clone(),
        mcp_disclosure: setup.mcp_disclosure.clone(),
        codemode: setup.codemode.clone(),
        context_window: setup.effective_context_window,
    });

    // Initial foreground session: resume id, else fresh.
    let initial_sid = match resume {
        Some(id) => {
            ensure_session_exists(id)?;
            id.to_string()
        }
        None => dtcloud_code_core::session_store::new_session_id(),
    };
    repl::run_repl(manager, initial_sid, config, provider, provider_entry, yolo).await
}

pub mod repl;

pub async fn chat_tui(
    model_override: Option<&str>,
    max_steps: Option<u32>,
    _yolo: bool,
    auto: bool,
    resume: Option<&str>,
    daemon: bool,
) -> anyhow::Result<()> {
    // Load config; if no API key is configured and we're on a TTY, guide the
    // user through entering one instead of bailing.
    let config = crate::commands::ensure_providers_or_guide(model_override)?;

    // M3（§D3）：TUI 的 /bg 双模式——daemon 在运行且显式 --daemon 时，/bg
    // 经 /daemon/bg 在 daemon 内执行（跨 TUI 退出存活）；前台 turn 仍本地。
    let daemon_bg = if daemon {
        let client = super::attach::AttachClient;
        if !client.daemon_running().await {
            anyhow::bail!(
                "attach 模式需要常驻 daemon：请先运行 `dtcode daemon start`（或去掉 --daemon）"
            );
        }
        Some(client)
    } else {
        None
    };

    // Shared agent prelude (see `commands::setup_provider_and_registry`).
    let setup =
        super::setup_provider_and_registry(&config, dtcloud_code_core::remote::active_target())
            .await?;
    let provider = setup.provider;
    let registry = setup.registry;
    let provider_entry = setup.provider_entry;
    let quota_log = setup.quota_log;

    // Session resume: look up the most recent session for this project. If a
    // pointer exists, reuse that id so the agent restores the prior
    // conversation; otherwise mint a fresh one. The TUI loads the message
    // history into the UI after `Agent::new` (see `run_tui`).
    let project_key = std::env::current_dir()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| ".".to_string());
    let session_id = match resume {
        Some(id) => {
            ensure_session_exists(id)?;
            id.to_string()
        }
        None => dtcloud_code_core::session_store::load_last_session(&project_key)
            .unwrap_or_else(dtcloud_code_core::session_store::new_session_id),
    };
    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    // 长期记忆注入（G1）：MEMORY 摘要 + 最近条目拼进 system 上下文。
    // 同步 SQLite/文件 IO 放阻塞线程，避免卡住 tokio runtime。
    if let Some(mem_ctx) = tokio::task::spawn_blocking(super::memory_injection_block)
        .await
        .ok()
        .flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&mem_ctx);
    }
    // Inject the vision-capability notice (mimo `system.ts` parity).
    let vision_notice = super::build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }
    // Inject DTCloud environment context (framework path, addons_ai dir,
    // module reuse index). Non-DTCloud projects: no-op.
    if let Some(ctx) =
        tokio::task::spawn_blocking(dtcloud_code_core::dtcloud::build_dtcloud_context)
            .await
            .ok()
            .flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }
    // dt_frame 上下文按当前工作区判定（业务代码写在工作区检出的 crates/dtadmin 内）。
    if let Some(ctx) =
        tokio::task::spawn_blocking(dtcloud_code_core::dtframe::build_dtframe_context)
            .await
            .ok()
            .flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        bg_concurrency: config.agent.bg_concurrency,
        allow_nested_bg: config.agent.allow_nested_bg,
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: setup.effective_context_window,
        auto_mode: auto || config.agent.auto_mode,
        cache_warming: config.agent.cache_warming,
        quota: config.quota.clone(),
        verify: config.verify.clone(),
        guardian: config.guardian.clone(),
    };

    crate::tui::app::run_tui(crate::tui::app::TuiConfig {
        provider,
        registry,
        agent_config,
        sandbox: super::build_sandbox(&config, dtcloud_code_permission::SandboxMode::default()),
        network_sandbox: super::build_network_sandbox(
            &config,
            dtcloud_code_permission::SandboxMode::default(),
        ),
        config,
        yolo: _yolo,
        daemon_bg,
        quota_log,
        mcp_disclosure: setup.mcp_disclosure,
        codemode: setup.codemode.clone(),
    })
    .await
}

/// Build the `/agent` help text listing both static natives and custom agents
/// loaded from `.dtcloud-code/agents/*.md` (对标 OpenCode `discover` + `draft.list`).
/// Static natives first (build/plan),then custom visible agents(用户扩展)。
fn build_agent_help(custom: &[dtcloud_code_permission::OwnedAgentIdentity]) -> String {
    let mut s = String::from("Available agents (name → mode + sandbox + approval):\n");
    for a in dtcloud_code_permission::AgentIdentity::natives_visible() {
        s.push_str("  /agent ");
        s.push_str(a.name);
        s.push_str("  →  ");
        s.push_str(a.mode.as_str());
        s.push_str(" + ");
        s.push_str(a.preset.sandbox.as_str());
        s.push_str(" + ");
        s.push_str(a.preset.approval.as_str());
        s.push_str("   ");
        s.push_str(a.description);
        s.push('\n');
    }
    // Custom agents from `.dtcloud-code/agents/*.md`(hidden 不进菜单)。
    for a in dtcloud_code_permission::visible_owned(custom) {
        s.push_str("  /agent ");
        s.push_str(&a.name);
        s.push_str("  →  ");
        s.push_str(a.mode.as_str());
        s.push_str(" + ");
        s.push_str(a.preset.sandbox.as_str());
        s.push_str(" + ");
        s.push_str(a.preset.approval.as_str());
        s.push_str("   ");
        if a.description.is_empty() {
            s.push_str("(custom agent)");
        } else {
            s.push_str(&a.description);
        }
        s.push_str("  \x1b[2m(custom)\x1b[0m\n");
    }
    s.push_str("\nSwitch with: /agent <name>   (example: /agent plan)");
    s
}

/// Apply an owned custom agent identity to the running agent — hot-switch
/// the three axes + system prompt + model override + provider isolation.
/// 对标静态 `AgentIdentity` 的 apply 路径但走 owned 字段(String 非 &'static)。
/// 对标参仓 `draft.update(agentID, (agent) => { ... })` 的热替换。
async fn apply_owned_identity(
    ident: &dtcloud_code_permission::OwnedAgentIdentity,
    config: &dtcloud_code_config::Config,
    yolo: bool,
    extra_dirs: &[std::path::PathBuf],
    agent: &std::sync::Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>,
    current_sandbox_mode: &mut dtcloud_code_permission::SandboxMode,
) {
    *current_sandbox_mode = ident.preset.sandbox;
    let gate = build_permission_gate(config, yolo, ident.preset.approval, ident.preset.sandbox);
    let sb = super::build_sandbox_with_extras(config, ident.preset.sandbox, extra_dirs);
    let net = super::build_network_sandbox(config, ident.preset.sandbox);
    let mut a = agent.lock().await;
    a.set_permission_gate(gate);
    a.set_sandbox(sb);
    a.set_network_sandbox(net);
    // Per-agent system prompt override = markdown body of the agent file.
    if let Some(prompt) = &ident.system_prompt {
        a.set_system_prompt(prompt);
    }
    // Per-agent model override.
    a.set_model_override(ident.model_override.clone());
    // Per-agent provider isolation(档B 后续档):按 ident.provider 名查 config
    // provider entry 重建真 provider 实例。未命中或 None 跳过(用当前 provider)。
    if let Some(prov_name) = &ident.provider {
        let new_cfg = config
            .providers
            .iter()
            .find(|p| p.name == *prov_name)
            .map(dtcloud_code_core::provider::provider_config_from_entry);
        match new_cfg {
            Some(cfg) => match dtcloud_code_core::provider::new_provider(cfg) {
                Ok(new_prov) => {
                    let new_prov: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> =
                        std::sync::Arc::from(new_prov);
                    a.set_provider(new_prov);
                    // set_provider 已清 model_override,需重设。
                    a.set_model_override(ident.model_override.clone());
                }
                Err(e) => {
                    eprintln!(
                        "\x1b[31magent 切换失败: provider '{prov_name}' 初始化失败: {e}\x1b[0m"
                    );
                    return;
                }
            },
            None => {
                eprintln!(
                    "\x1b[33m警告: identity '{}' 的 provider '{}' 未在 config 中找到,保留当前 provider\x1b[0m",
                    ident.name, prov_name
                );
            }
        }
    }
    drop(a);
    let desc = if ident.description.is_empty() {
        "custom agent"
    } else {
        &ident.description
    };
    eprintln!("\x1b[1;36magent 已切换 → {}\x1b[0m  ({})", ident.name, desc);
}

/// Build a permission gate from config.
/// `chat` is interactive: an `ask` policy prompts the user (with session-grant
/// memoization). Previously Ask silently allowed, bypassing the policy entirely.
fn build_permission_gate(
    config: &dtcloud_code_config::Config,
    yolo: bool,
    approval_policy: dtcloud_code_permission::ApprovalPolicy,
    sandbox_mode: dtcloud_code_permission::SandboxMode,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::agent::PermissionGate>> {
    // --yolo / danger-full-access + never: allow everything (no gate).
    if yolo
        || (matches!(
            sandbox_mode,
            dtcloud_code_permission::SandboxMode::DangerFullAccess
        ) && matches!(
            approval_policy,
            dtcloud_code_permission::ApprovalPolicy::Never
        ))
    {
        return None;
    }
    // Dual-axis breakdown (Tier 5A): edit auto + command ask for OnRequest.
    let (mode, edit_mode, bash_mode) = dtcloud_code_permission::resolve_dual_modes(
        approval_policy,
        &config.permissions.edit_mode,
        &config.permissions.command_mode,
    );
    let policy = dtcloud_code_permission::policy_from_config_dual(
        mode,
        edit_mode,
        bash_mode,
        &config.permissions.deny,
        &config.permissions.allow,
        &config.permissions.ask,
    );
    // Interactive: StdinApprover wraps the blocking TTY prompt in
    // spawn_blocking so the tokio runtime is not stalled while we wait for
    // the user's keypress.
    Some(std::sync::Arc::new(
        dtcloud_code_permission::Gate::with_approver(
            policy,
            Some(std::sync::Arc::new(dtcloud_code_permission::StdinApprover)),
        )
        .with_persist_hook(persist_amendment_hook(&config.permissions.persist_target)),
    ))
}

/// `AllowAlways` 持久化 hook：把批准的前缀规则写入用户配置
/// `[permissions].allow`。失败仅告警（会话内授权不受影响）。
fn persist_amendment_hook(target: &str) -> std::sync::Arc<dyn Fn(&str) + Send + Sync> {
    // 项目级持久化([permissions].persist_target = "project"):规则随项目
    // 走、可入库共享;默认仍写用户配置,历史行为不变。
    let to_project = target == "project";
    std::sync::Arc::new(move |rule: &str| {
        let result = if to_project {
            dtcloud_code_config::append_permission_allow_rule_to_project(rule)
        } else {
            dtcloud_code_config::append_permission_allow_rule(rule)
        };
        match result {
            Err(e) => {
                tracing::warn!(rule, error = %e, "persist AllowAlways rule failed");
            }
            Ok(()) if to_project => {
                eprintln!("[90m  已持久化规则到项目配置 dtcloud-code.toml: {rule}[0m");
            }
            Ok(()) => {
                eprintln!("[90m  已持久化规则到用户配置: {rule}[0m");
            }
        }
    })
}

/// Drain an `mpsc::Receiver<String>` for accumulated text with a hard deadline.
///
/// Background-context: `chat()` spawns a fire-and-forget task that streams
/// LLM chunks into the receiver. If the provider hangs (network stall,
/// server keeps the connection open without sending), the original
/// `while let Some(delta) = rx.recv().await` loop would block the chat
/// path forever. Wrapping it in `tokio::time::timeout` lets us abandon
/// the wait and continue with whatever (possibly empty) prefix we have.
///
/// On timeout: returns the partial buffer and logs a `tracing::warn!`.
/// The chat loop tolerates an empty title — see
/// `session_title::sanitize_generated_title`, which already returns
/// `None` for short/empty input.
///
/// `context` is included in the warn log so multiple call-sites can be
/// disambiguated in production logs.
async fn drain_title_with_timeout(
    mut rx: tokio::sync::mpsc::Receiver<String>,
    timeout: std::time::Duration,
    context: &str,
) -> String {
    let mut buf = String::new();
    let drain = async {
        while let Some(delta) = rx.recv().await {
            buf.push_str(&delta);
        }
    };
    match tokio::time::timeout(timeout, drain).await {
        Ok(()) => buf,
        Err(_) => {
            tracing::warn!(
                context,
                timeout_secs = timeout.as_secs(),
                "title generation timed out"
            );
            buf
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::provider::MockProvider;
    use dtcloud_code_core::quota_log::UsageLog;
    use dtcloud_code_core::session_manager::AgentFactory;
    use dtcloud_code_core::tool::Registry;

    /// Bug C1 regression: `ChatAgentFactory::build` must attach the shared
    /// `quota_log` (no longer constructing a fresh one). Before the fix the
    /// factory opened a brand-new `UsageLog` from `default_path()` which
    /// happened to match what `setup_provider_and_registry` gave the
    /// `CheckQuota` tool, so chat happened to work — but the path is now
    /// shared, so any future divergence between the two can't silently
    /// disconnect the tool from the agent's writes.
    #[test]
    fn chat_factory_attaches_shared_quota_log() {
        let provider: Arc<dyn dtcloud_code_core::provider::Provider> =
            Arc::new(MockProvider::new("mock", "mock-model"));
        let registry = Arc::new(Registry::new());
        let config = Arc::new(dtcloud_code_config::Config::default());
        let quota_log = Arc::new(UsageLog::open(std::path::PathBuf::from("/dev/null")));
        let factory = ChatAgentFactory {
            provider: provider.clone(),
            registry,
            config,
            system_prompt: String::new(),
            yolo: true,
            max_steps: 1,
            max_subagent_depth: 0,
            context_window: 0,
            auto_mode: false,
            quota_log: Arc::clone(&quota_log),
            capability_candidates: Vec::new(),
            capability_log: None,
            mcp_disclosure: None,
            codemode: None,
        };
        let agent = factory.build("session-1").expect("build");
        let attached = agent
            .quota_log()
            .expect("ChatAgentFactory::build must attach quota_log");
        assert!(
            Arc::ptr_eq(attached, &quota_log),
            "factory must share the same Arc<UsageLog> handle (Bug C1)"
        );
    }

    /// I12 regression: `drain_title_with_timeout` must abandon the wait
    /// and return the partial buffer when the deadline fires — otherwise a
    /// hung provider stream would block the welcome-title path forever.
    #[tokio::test(start_paused = true)]
    async fn drain_title_returns_when_sender_closes_normally() {
        // Happy path: sender sends a few deltas, then drops tx → receiver
        // gets None → drain returns the concatenated buffer inside the
        // timeout window.
        let (tx, rx) = tokio::sync::mpsc::channel::<String>(4);
        tx.send("hello".into()).await.unwrap();
        tx.send(" world".into()).await.unwrap();
        drop(tx);

        let started = std::time::Instant::now();
        let text = drain_title_with_timeout(rx, std::time::Duration::from_secs(15), "test").await;
        let elapsed = started.elapsed();

        assert_eq!(text, "hello world");
        // Paused clock + normal close should return well before 15s of
        // simulated time.
        assert!(
            elapsed < std::time::Duration::from_secs(15),
            "normal close should return immediately, not wait for timeout"
        );
    }

    /// Hung-stream regression: the sender emits one chunk, then never
    /// closes the channel. The drain must time out (not loop forever)
    /// and return the partial buffer.
    #[tokio::test(start_paused = true)]
    async fn drain_title_aborts_on_hung_sender() {
        let (tx, rx) = tokio::sync::mpsc::channel::<String>(4);
        tx.send("partial".into()).await.unwrap();
        // Intentionally keep `tx` alive — recv() will block forever
        // without timeout wrapping.

        let started = std::time::Instant::now();
        let text = drain_title_with_timeout(rx, std::time::Duration::from_secs(1), "hung").await;
        let elapsed = started.elapsed();

        // Partial prefix preserved.
        assert_eq!(text, "partial");
        // Paused clock: the function only "elapses" real time after we
        // advance the runtime. We advanced it by sleeping 16s of virtual
        // time inside the helper (the 1s timeout fires after clock +
        // 1s). With paused clock this returns the moment the timeout
        // would fire, but the runtime still needs to be driven — so
        // elapsed should be at most a few ms of wall time.
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "hung drain must return quickly (wall time), got {elapsed:?}"
        );
        // Cleanup: drop the lingering tx so the test runtime can exit.
        drop(tx);
    }
}
