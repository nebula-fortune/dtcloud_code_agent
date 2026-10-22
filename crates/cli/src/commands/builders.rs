//! Agent 装配 builder：webhooks / 权限 Gate / 文件沙箱 / 网络沙箱
//! （从 `commands/mod.rs` 拆出）。

/// Extract webhook URLs from config for agent notification.
pub fn build_webhooks(config: &dtcloud_code_config::Config) -> Vec<String> {
    config
        .webhooks
        .webhooks
        .iter()
        .map(|w| w.url.clone())
        .collect()
}

/// Build a permission gate from config.
/// `run` is non-interactive: an `ask` policy DENIES (previously it silently
/// allowed, defeating the whole permission layer). Use `chat` for prompts.
pub(crate) fn build_permission_gate(
    config: &dtcloud_code_config::Config,
    yolo: bool,
    approval_policy: dtcloud_code_permission::ApprovalPolicy,
    sandbox_mode: dtcloud_code_permission::SandboxMode,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::agent::PermissionGate>> {
    // --yolo / danger-full-access + never: skip the gate entirely (raw access).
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
    // Use the approval policy's dual-axis breakdown (Tier 5A: Auto Edit =
    // edit auto + command ask), letting `[permissions].edit_mode` /
    // `.command_mode` config override either axis. The policy layer still
    // honours the explicit deny/allow/ask lists from config.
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
    // Non-interactive (run): no approver → Ask fails closed.
    Some(std::sync::Arc::new(dtcloud_code_permission::Gate::new(
        policy,
    )))
}

/// Build a file sandbox from the `[sandbox]` config section + the active mode.
///
/// `read-only` mode still builds a sandbox (to keep the workspace root for
/// path normalisation) but every write is blocked at check time. `danger-full-access`
/// builds a sandbox that short-circuits to Ok on every write.
pub fn build_sandbox(
    config: &dtcloud_code_config::Config,
    mode: dtcloud_code_permission::SandboxMode,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::sandbox::FileSandbox>> {
    build_sandbox_with_extras(config, mode, &[])
}

/// Like [`build_sandbox`] but merges extra runtime-added writable
/// directories into the sandbox's `allow_write` list. Used by the
/// `/add-dir` slash command: each added dir is canonicalised and
/// deduped against the config-provided `allow_write` before being
/// passed in, so the resulting sandbox accepts writes to the workspace
/// root, the config extras, and the runtime extras alike.
///
/// The same `mode` preset applies to all roots — `/add-dir` does not
/// change the access preset, only the set of writable paths. A subsequent
/// `/mode` switch must re-call this with the new mode + accumulated
/// extras to preserve the added directories across preset changes.
pub fn build_sandbox_with_extras(
    config: &dtcloud_code_config::Config,
    mode: dtcloud_code_permission::SandboxMode,
    runtime_extras: &[std::path::PathBuf],
) -> Option<std::sync::Arc<dyn dtcloud_code_core::sandbox::FileSandbox>> {
    let sb = &config.sandbox;
    // Combine config-level allow_write with runtime extras, as canonicalised
    // strings. Sandbox::from_config normalises each entry (canonicalize-or-
    // lexical-normalise), so feed it raw strings. Dedupe at the string level
    // — the normaliser is idempotent on already-canonical absolute paths.
    let mut combined: Vec<String> = sb.allow_write.clone();
    for p in runtime_extras {
        let s = p.display().to_string();
        if !combined.iter().any(|c| c == &s) {
            combined.push(s);
        }
    }
    let sandbox = dtcloud_code_permission::Sandbox::from_config(
        &sb.workspace_root,
        &combined,
        &sb.forbid_read,
        &sb.read_only_paths,
    )
    .with_mode(mode)
    .with_deny_paths(sb.deny_paths.iter().map(std::path::PathBuf::from).collect())
    .with_writable_roots(
        sb.writable_roots
            .iter()
            .map(|r| {
                dtcloud_code_permission::WritableRoot::new(
                    std::path::PathBuf::from(&r.root),
                    r.read_only_subpaths
                        .iter()
                        .map(std::path::PathBuf::from)
                        .collect(),
                )
            })
            .collect(),
    );
    Some(std::sync::Arc::new(sandbox))
}

/// Build a network egress sandbox from the `[network]` config section + the
/// active file-sandbox mode. When `[network].mode` is empty, the network mode
/// is derived from the file-sandbox mode (`read-only` → disabled, otherwise
/// enabled) so `/mode plan` disables egress without an explicit `[network]`
/// section. Returning `Some` always (a default `Enabled` policy is a no-op
/// that preserves the pre-network-sandbox behavior), matching
/// [`build_sandbox`]'s "always wire something" contract.
pub fn build_network_sandbox(
    config: &dtcloud_code_config::Config,
    sandbox_mode: dtcloud_code_permission::SandboxMode,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::network::NetworkSandbox>> {
    let nc = &config.network;
    let default_mode = dtcloud_code_permission::NetworkMode::for_sandbox_mode(sandbox_mode);
    let policy = dtcloud_code_permission::NetworkPolicy::from_config(
        &nc.mode,
        default_mode,
        &nc.allowed_schemes,
        &nc.allowed_hosts,
        &nc.denied_hosts,
    );
    Some(std::sync::Arc::new(policy))
}

// ── 统一 agent 装配入口 ─────────────────────────────────────────────────────

/// 统一 agent 装配参数：serve/feishu/wecom/chat/run/task-run/TUI 各入口的
/// builder 链曾各自手写，已发生过配置漂移（wecom 漏挂沙箱）。现在所有入口
/// 共用 [`assemble_agent`]，只通过本结构体传差异参数。
///
/// 用法：`AgentAssembly::new(config)` 给出公共默认（非交互 gate——Ask
/// fail-closed、默认 policy/mode、可选件全关），调用方用结构体更新语法
/// 只覆盖自己的差异字段：
///
/// ```ignore
/// assemble_agent(provider, registry, agent_config, AgentAssembly {
///     yolo: self.yolo,
///     routing: true,
///     quota_log: Some(Arc::clone(&self.quota_log)),
///     ..AgentAssembly::new(&self.config)
/// });
/// ```
pub struct AgentAssembly<'a> {
    /// 配置来源（permissions / sandbox / network / routing / capabilities / webhooks）。
    pub config: &'a dtcloud_code_config::Config,
    /// `--yolo`：跳过权限 gate（文件/网络沙箱仍然挂载）。
    pub yolo: bool,
    /// 审批策略。多数入口用 `ApprovalPolicy::default()`；`run` 入口由 CLI 参数指定。
    pub approval_policy: dtcloud_code_permission::ApprovalPolicy,
    /// 文件沙箱模式。多数入口用 `SandboxMode::default()`；`run` 入口由 CLI 参数指定。
    pub sandbox_mode: dtcloud_code_permission::SandboxMode,
    /// 预构建 gate 覆盖（TUI 的 `TuiApprover` 交互 gate）。`Some(gate_opt)` 时
    /// 直接使用、跳过内置的非交互 gate 构造；`None` = 走 [`build_permission_gate`]。
    pub gate_override: Option<Option<std::sync::Arc<dyn dtcloud_code_core::agent::PermissionGate>>>,
    /// 预构建文件沙箱覆盖（TUI 从 `TuiConfig` 带入已构建实例）。
    pub sandbox_override:
        Option<Option<std::sync::Arc<dyn dtcloud_code_core::sandbox::FileSandbox>>>,
    /// 预构建网络沙箱覆盖（同 `sandbox_override`）。
    pub network_sandbox_override:
        Option<Option<std::sync::Arc<dyn dtcloud_code_core::network::NetworkSandbox>>>,
    /// 共享 usage log（Bug C1：所有入口必须挂载同一个 `Arc<UsageLog>`，
    /// 否则该入口的 `Chunk::Usage` 不会进 `~/.dtcloud-code/usage.jsonl`）。
    pub quota_log: Option<std::sync::Arc<dtcloud_code_core::quota_log::UsageLog>>,
    /// 挂 webhook 通知（feishu / wecom / run 入口）。
    pub webhooks: bool,
    /// 挂 subagent 工具能力。
    pub subagent_capability: bool,
    /// 挂 `[routing]` 模型路由配置（serve/feishu/wecom 入口）。
    pub routing: bool,
    /// 能力漏斗候选能力卡（阶段 20）。空 Vec = 漏斗退化为默认 provider。
    pub capability_candidates: Vec<(String, dtcloud_code_core::capabilities::ModelCapabilities)>,
    /// 能力数据采集日志（阶段 20）。None = 不采集。
    pub capability_log: Option<std::sync::Arc<dtcloud_code_core::capability_log::CapabilityLog>>,
    /// 挂 `[capabilities]` 能力路由配置（serve/feishu/wecom/chat/task-run 入口）。
    pub capabilities: bool,
    /// 挂 git workflow（chat/TUI 入口）。
    pub git_workflow: bool,
    /// MCP 按需披露目录（`[mcp].on_demand` 折叠生效时由 provider_setup 提供）。
    /// None = MCP 工具全量注册的旧行为。
    pub mcp_disclosure: Option<std::sync::Arc<dtcloud_code_core::mcp_disclosure::McpDisclosure>>,
    /// Code Mode 句柄（[codemode].enabled 时由 provider_setup 提供）。
    /// assemble_agent 把最终 gate 注入句柄——嵌套工具调用逐个过闸。
    pub codemode: Option<dtcloud_code_tool_codemode::CodeModeHandle>,
    /// Schema 灰度打点（切片 3c，RFC §4.5）。None = 不打点。
    pub schema_log: Option<std::sync::Arc<dtcloud_code_core::schema_metrics::SchemaMetricsLog>>,
}

impl<'a> AgentAssembly<'a> {
    /// 公共默认：非交互 gate（Ask fail-closed）+ 默认 policy/mode +
    /// 默认沙箱模式，可选件全部关闭。各入口只覆盖差异字段。
    pub fn new(config: &'a dtcloud_code_config::Config) -> Self {
        Self {
            config,
            yolo: false,
            approval_policy: dtcloud_code_permission::ApprovalPolicy::default(),
            sandbox_mode: dtcloud_code_permission::SandboxMode::default(),
            gate_override: None,
            sandbox_override: None,
            network_sandbox_override: None,
            quota_log: None,
            webhooks: false,
            subagent_capability: false,
            routing: false,
            capability_candidates: Vec::new(),
            capability_log: None,
            capabilities: false,
            git_workflow: false,
            mcp_disclosure: None,
            codemode: None,
            schema_log: None,
        }
    }
}

/// 统一 agent 装配：按固定顺序挂载 gate → 文件沙箱 → 网络沙箱 → 可选件。
/// 各 builder 调用设置的是相互独立的字段，顺序不影响最终行为；此处固定为
/// serve/feishu 入口原有的顺序。
pub fn assemble_agent(
    provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider>,
    registry: std::sync::Arc<dtcloud_code_core::tool::Registry>,
    agent_config: dtcloud_code_core::agent::AgentConfig,
    assembly: AgentAssembly<'_>,
) -> dtcloud_code_core::agent::Agent {
    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    let gate = match assembly.gate_override {
        Some(gate) => gate,
        None => build_permission_gate(
            assembly.config,
            assembly.yolo,
            assembly.approval_policy,
            assembly.sandbox_mode,
        ),
    };
    // Code Mode 嵌套调用的权限闸与 agent 同源（gate_override 亦被尊重）。
    // 已知限制：TUI /mode 热切重建的 gate 暂不回灌（见 codemode PR 说明）。
    if let Some(handle) = &assembly.codemode {
        handle.set_gate(gate.clone());
    }
    if let Some(gate) = gate {
        agent = agent.with_permission_gate_arc(Some(gate));
    }
    let sandbox = assembly
        .sandbox_override
        .unwrap_or_else(|| build_sandbox(assembly.config, assembly.sandbox_mode));
    agent = agent.with_sandbox(sandbox);
    let network_sandbox = assembly
        .network_sandbox_override
        .unwrap_or_else(|| build_network_sandbox(assembly.config, assembly.sandbox_mode));
    agent = agent.with_network_sandbox(network_sandbox);
    // Batch 7.1 切片 3a：codemode 嵌套调用与顶层工具同源沙箱 + 审批串行化
    // （RFC §4.2 NestedCallContext）。
    if let Some(handle) = &assembly.codemode {
        handle.set_nested_guard(agent.nested_guard_context());
    }
    if assembly.subagent_capability {
        agent = agent.with_subagent_capability(provider.clone(), registry.clone());
    }
    if assembly.webhooks {
        agent = agent.with_webhooks(build_webhooks(assembly.config));
    }
    if let Some(log) = assembly.quota_log {
        agent = agent.with_quota_log(log);
    }
    // Schema 灰度打点（切片 3c）：tools_snapshot 上的遥测，缺省不接。
    if let Some(log) = assembly.schema_log {
        agent = agent.with_schema_log(log);
    }
    if assembly.routing {
        agent = agent.with_routing(assembly.config.routing.clone());
    }
    // 阶段 20：注入能力漏斗候选 + 采集日志 + 能力路由配置。
    // 空 candidates / None log 与 Agent::new 的默认值相同，是 no-op。
    agent = agent.with_capability_candidates(assembly.capability_candidates);
    if let Some(log) = assembly.capability_log {
        agent = agent.with_capability_log(log);
    }
    if assembly.capabilities {
        agent = agent.with_capabilities(assembly.config.capabilities.clone());
    }
    if assembly.git_workflow {
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        agent = agent.with_git_workflow(std::sync::Arc::new(
            dtcloud_code_core::git_workflow::GitWorkflow::open(&cwd),
        ));
    }
    // MCP 按需披露目录：agent 侧的请求装配 / dispatch 回落都从它取数。
    if let Some(disclosure) = assembly.mcp_disclosure {
        agent = agent.with_mcp_disclosure(disclosure);
    }
    agent
}

/// Schema 灰度打点 handle 的统一创建点（切片 3c，RFC §4.5）：落盘
/// `~/.dtcloud-code/schema_usage.jsonl`；`$HOME` 缺失时降级 `/dev/null`
/// （遥测不得影响主流程）。chat/serve/TUI 各入口共用，避免各自拼路径。
pub(crate) fn schema_metrics_log(
) -> std::sync::Arc<dtcloud_code_core::schema_metrics::SchemaMetricsLog> {
    let path = dtcloud_code_core::util::dtcloud_data_dir()
        .map(|dir| dir.join("schema_usage.jsonl"))
        .unwrap_or_else(|| std::path::PathBuf::from("/dev/null"));
    std::sync::Arc::new(dtcloud_code_core::schema_metrics::SchemaMetricsLog::open(
        path,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_provider() -> std::sync::Arc<dyn dtcloud_code_core::provider::Provider> {
        std::sync::Arc::new(dtcloud_code_core::provider::MockProvider::new(
            "mock",
            "mock-model",
        ))
    }

    fn test_agent_config() -> dtcloud_code_core::agent::AgentConfig {
        dtcloud_code_core::agent::AgentConfig {
            max_steps: 1,
            system_prompt: String::new(),
            session_id: "test-session".to_string(),
            max_subagent_depth: 0,
            context_window: 0,
            auto_mode: false,
            cache_warming: false,
            quota: dtcloud_code_config::quota::QuotaConfig::default(),
            guardian: Default::default(),
            verify: Default::default(),
        }
    }

    /// 默认装配（公共路径）：必须带非交互权限 gate + 文件沙箱 + 网络沙箱。
    /// 这是 wecom 漏挂沙箱事故的根因防线——任何入口走 `assemble_agent`
    /// 就不可能再漏掉三件套。
    #[test]
    fn default_assembly_attaches_gate_and_sandboxes() {
        let config = dtcloud_code_config::Config::default();
        let agent = assemble_agent(
            test_provider(),
            std::sync::Arc::new(dtcloud_code_core::tool::Registry::new()),
            test_agent_config(),
            AgentAssembly::new(&config),
        );
        assert!(
            agent.permission_gate_arc().is_some(),
            "default assembly must carry a permission gate"
        );
        assert!(
            agent.sandbox_arc().is_some(),
            "default assembly must carry a file sandbox"
        );
        assert!(
            agent.network_sandbox_arc().is_some(),
            "default assembly must carry a network sandbox"
        );
        // 默认可选件全关：quota log 不挂。
        assert!(agent.quota_log().is_none());
    }

    /// yolo 语义：跳过权限 gate 但保留沙箱；共享 quota_log 按 Arc 透传（C1）。
    #[test]
    fn yolo_skips_gate_keeps_sandboxes_and_shares_quota_log() {
        let config = dtcloud_code_config::Config::default();
        let quota_log = std::sync::Arc::new(dtcloud_code_core::quota_log::UsageLog::open(
            std::path::PathBuf::from("/dev/null"),
        ));
        let agent = assemble_agent(
            test_provider(),
            std::sync::Arc::new(dtcloud_code_core::tool::Registry::new()),
            test_agent_config(),
            AgentAssembly {
                yolo: true,
                quota_log: Some(std::sync::Arc::clone(&quota_log)),
                ..AgentAssembly::new(&config)
            },
        );
        assert!(agent.permission_gate_arc().is_none());
        assert!(agent.sandbox_arc().is_some());
        assert!(agent.network_sandbox_arc().is_some());
        let attached = agent.quota_log().expect("quota_log must be attached");
        assert!(
            std::sync::Arc::ptr_eq(attached, &quota_log),
            "assemble_agent must share the same Arc<UsageLog> handle"
        );
    }
}
