//! CLI subcommand implementations.

use std::path::Path;

pub mod auto_distill;
pub mod chat;
pub mod doctor;
pub mod editor;
pub mod feishu;
pub mod wecom;
pub mod init;
pub mod login;
pub mod plugin;
pub mod plugin_tools;
pub mod run;
pub mod serve;
pub mod setup;
pub mod task_run;
pub mod update;
pub mod webui_cmd;
pub mod wizard;

pub async fn setup() -> anyhow::Result<()> {
    // Prefer the new 3-step wizard (language + provider preset + confirm),
    // which supersedes the legacy single-question config::loader::setup_wizard.
    crate::commands::wizard::first_run_wizard()
        .map_err(|e| anyhow::anyhow!("setup failed: {e}"))?;
    Ok(())
}

/// Load config; if no API key is configured, interactively guide the user
/// through entering one when stdin is a TTY. Non-interactive contexts (piped
/// stdin, scripts, CI) keep the original hard error so they fail loudly
/// instead of blocking on a prompt that can never be answered.
///
/// The entered key is persisted to `~/.dtcloud-code/credentials` (mode 0600)
/// and re-applied on every subsequent run, so the user only enters it once.
/// A real `export DEEPSEEK_API_KEY=...` in the shell still takes precedence.
pub fn ensure_providers_or_guide(
    model_override: Option<&str>,
) -> anyhow::Result<dtcloud_code_config::Config> {
    let config = dtcloud_code_config::loader::load_or_auto(model_override);
    if !config.providers.is_empty() {
        return Ok(config);
    }

    // Non-interactive: keep the original hard error for scripts/pipes.
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        anyhow::bail!(
            "No API key found.\n\
             Set DEEPSEEK_API_KEY=sk-... in your environment, or\n\
             run `dtcode setup` to create a config file."
        );
    }

    // Interactive: guide the user to input their key right now.
    use std::io::{BufRead, Write};
    eprintln!("\n\x1b[1m未检测到 API key。\x1b[0m");
    eprintln!(
        "  输入后将保存到 \x1b[36m~/.dtcloud-code/credentials\x1b[0m（权限 0600），以后自动加载。"
    );
    eprintln!("  如需修改，可直接编辑该文件或设置环境变量覆盖。\n");
    eprint!("\x1b[1m请输入 DEEPSEEK_API_KEY (sk-...):\x1b[0m ");
    std::io::stderr().flush().ok();

    let mut key = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut key)
        .map_err(|e| anyhow::anyhow!("读取输入失败: {e}"))?;
    let key = key.trim();
    if key.is_empty() {
        anyhow::bail!("未输入 key，已取消。请设置 DEEPSEEK_API_KEY 后重试。");
    }

    // Persist to ~/.dtcloud-code/credentials so it survives across runs.
    if let Err(e) = dtcloud_code_config::credentials::set("DEEPSEEK_API_KEY", key) {
        eprintln!("\x1b[33m警告：保存凭据失败 ({e})，本次会话仍可继续。\x1b[0m");
    }
    // Also inject into the current process so load_or_auto picks it up now.
    std::env::set_var("DEEPSEEK_API_KEY", key);

    let config = dtcloud_code_config::loader::load_or_auto(model_override);
    if config.providers.is_empty() {
        anyhow::bail!("输入的 key 无效，配置仍未就绪。");
    }
    Ok(config)
}

/// The shared agent prelude assembled by [`setup_provider_and_registry`]:
/// the wired-up provider handle, the populated tool registry, and the resolved
/// provider entry. Carries exactly the pieces every command used to build by
/// hand, so per-command wiring (system prompt, sandbox, gate, network,
/// subagent) can stay where the genuine differences live.
pub struct ProviderSetup {
    /// The instantiated default provider.
    pub provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider>,
    /// Tool registry with all built-ins + codegraph tools registered.
    pub registry: std::sync::Arc<dtcloud_code_core::tool::Registry>,
    /// The resolved provider entry (owned clone). Used by `build_vision_notice`
    /// and per-command model menus.
    pub provider_entry: dtcloud_code_config::ProviderEntry,
    /// Shared usage log handle. `chat` / `serve` / `feishu` factories, and the
    /// `run` one-shot agent, must all attach this via `with_quota_log` so
    /// `Chunk::Usage` events are appended to `~/.dtcloud-code/usage.jsonl`.
    /// `run`/`serve`/`feishu` previously skipped the attach and silently
    /// dropped quota tracking (Bug C1).
    pub quota_log: std::sync::Arc<dtcloud_code_core::quota_log::UsageLog>,
    pub _mcp_runtime: plugin_tools::ConnectedTools,
}

/// Assemble the agent prelude shared by every command:
///
/// 1. Register the `openai` + `claude` provider factories (idempotent).
/// 2. Resolve the active provider entry (`config.default_model`, else first).
/// 3. Build a `ProviderConfig` from it and instantiate the provider (`Arc`).
/// 4. Build the tool registry (`all_builtins(remote)` + `all_codegraph_tools`).
///
/// `remote` is the active `--remote` workspace target for SSH-routed Bash. Pass
/// [`dtcloud_code_core::remote::active_target()`] for interactive commands, or
/// `None` for detached background runners (e.g. `task_run`).
///
/// This replaces ~30 lines of near-verbatim prelude that used to drift between
/// `run`, `chat`, `chat_tui`, `serve`, `feishu`, `webui`, and `task_run` — the
/// drift itself caused real bugs (`task_run` once dropped the sandbox, `serve`
/// dropped the DTCloud context). The prelude is now single-sourced here.
///
/// System-prompt assembly is intentionally left to each caller: it varies
/// (vision notice / DTCloud context / task-runner prompt) and unifying it would
/// change behaviour, which this refactor forbids.
pub async fn setup_provider_and_registry(
    config: &dtcloud_code_config::Config,
    remote: Option<std::sync::Arc<dtcloud_code_core::remote::RemoteTarget>>,
) -> anyhow::Result<ProviderSetup> {
    // Register the "openai" + "claude" provider factories (idempotent).
    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

    // Instantiate the default provider.
    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or_else(|| anyhow::anyhow!("no provider found"))?;

    let provider_cfg = dtcloud_code_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key: provider_entry.api_key.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
        // Bug C2: when the user wrote a short alias in `[[providers]]` (e.g.
        // `model_alias = "claude-3-5-sonnet"` while the wire model is
        // `claude-3-5-sonnet-20240620`), plumb it through so the provider
        // can expose it via `Provider::short_alias()` and `check_quota`
        // matches the user's `[quota.<name>]` lookup key.
        model_alias: provider_entry.model_alias.clone(),
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| anyhow::anyhow!("provider init failed: {e}"))?;
    let provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> =
        std::sync::Arc::from(provider);

    // Build tool registry with all built-ins + codegraph tools.
    // 档A remote workspace: when --remote is active, the global target attaches
    // to the Bash tool instance so its commands route over SSH. Other tools
    // still operate locally (the intentional档A scope).
    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins(remote) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let mcp_runtime = plugin_tools::connect(config).await;
    for tool in &mcp_runtime.tools {
        registry.register(tool.clone());
    }
    // 档B: 注册 check_quota (需要真实 config + log, 不属于通用 all_builtins).
    // HOME 未设置时 fall back 到 /dev/null, 工具此时返回空结果但不报错.
    // 同一份 quota_log handle 也被外露到 ProviderSetup,供 chat/serve/feishu/run
    // 工厂/one-shot agent 通过 `with_quota_log` 挂到 agent 上(Bug C1 修复)。
    //
    // Resolution goes through the shared `dtcloud_data_dir()` helper so the
    // HOME-unset warning lives in exactly one place and stays consistent with
    // `/usage` (which uses the same helper and surfaces the warning via
    // `tracing` before bailing). M6 reconciliation: both call sites emit the
    // same `tracing::warn!` line, then diverge on action (`/usage` skips,
    // `setup_provider_and_registry` falls back to `/dev/null`).
    let quota_log_path =
        dtcloud_code_core::util::dtcloud_data_dir()
            .map(|dir| dir.join("usage.jsonl"))
            .unwrap_or_else(|| {
                tracing::warn!("$HOME unset; quota tracking disabled (writing to /dev/null)");
                std::path::PathBuf::from("/dev/null")
            });
    let quota_log = std::sync::Arc::new(
        dtcloud_code_core::quota_log::UsageLog::open(quota_log_path),
    );
    registry.register(std::sync::Arc::new(
        dtcloud_code_tool_builtin::CheckQuota::new(
            std::sync::Arc::new(config.quota.clone()),
            std::sync::Arc::clone(&quota_log),
        ),
    ));
    let registry = std::sync::Arc::new(registry);

    Ok(ProviderSetup {
        provider,
        registry,
        provider_entry: provider_entry.clone(),
        quota_log,
        _mcp_runtime: mcp_runtime,
    })
}

/// Configuration for a non-interactive run.
pub struct RunConfig<'a> {
    pub prompt: &'a str,
    pub model_override: Option<&'a str>,
    pub max_steps: Option<u32>,
    pub yolo: bool,
    pub auto: bool,
    pub use_planner: bool,
    pub sandbox_mode: dtcloud_code_permission::SandboxMode,
    pub approval_policy: dtcloud_code_permission::ApprovalPolicy,
    /// Goal Mode selection. See [`GoalSelection`] for the create-vs-resume
    /// contract — replaces the old `Option<String>` sentinel where the
    /// literal `"new"` was overloaded to mean "create".
    pub goal: Option<GoalSelection>,
}

/// Goal Mode selection. Replaces the `Option<String>` shape where
/// `--goal "new"` was overloaded to mean "create" and every other string
/// was treated as a resume id (silently failing for anything that didn't
/// match an existing goal). The CLI surface is:
///   `--goal <description>`        → `Create { description }`
///   `--resume <id>` / `--goal-mode <id>` → `Resume { id }`
/// Combinations of `--goal` + `--resume` at the same level are rejected
/// at resolution time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalSelection {
    /// Create a new goal with this description.
    Create { description: String },
    /// Resume an existing goal by id.
    Resume { id: String },
}

impl GoalSelection {
    /// Resolve the subcommand's `--resume` / `--goal-mode` overrides on top
    /// of the global flags. Returns:
    ///   - `Ok(None)` if no goal flag was set anywhere (no-op for run loop)
    ///   - `Ok(Some(GoalSelection::Create | Resume))` for the resolved case
    ///   - `Err` for invalid combinations
    pub fn resolve(
        global_goal: Option<&str>,
        global_resume: Option<&str>,
        sub_resume: Option<&str>,
        sub_goal_mode: Option<&str>,
    ) -> anyhow::Result<Option<Self>> {
        // Subcommand-level resume / goal-mode override the global --goal.
        // This matches the old "first set wins" priority and keeps
        // backwards-compatible behavior for `run --resume X` when the user
        // also passed a global `--goal` by mistake (the subcommand value
        // wins; we don't error, since the use case is "I changed my mind").
        let sub = sub_resume.or(sub_goal_mode);
        if let Some(id) = sub {
            return Ok(Some(Self::Resume { id: id.to_string() }));
        }

        match (global_goal, global_resume) {
            (None, None) => Ok(None),
            (Some(_), Some(_)) => Err(anyhow::anyhow!(
                "--goal and --resume cannot be combined; pick one"
            )),
            (None, Some(id)) => Ok(Some(Self::Resume { id: id.to_string() })),
            (Some("list"), _) => Err(anyhow::anyhow!(
                "--goal list must be passed on its own (no other flags); \
                 it lists goals and exits"
            )),
            (Some(""), None) => Err(anyhow::anyhow!(
                "--goal requires a non-empty description"
            )),
            (Some(desc), None) => Ok(Some(Self::Create {
                description: desc.to_string(),
            })),
        }
    }
}

pub async fn run(cfg: RunConfig<'_>) -> anyhow::Result<()> {
    let RunConfig {
        prompt,
        model_override,
        max_steps,
        yolo,
        auto,
        use_planner,
        sandbox_mode,
        approval_policy,
        goal,
    } = cfg;
    // Load config; if no API key is configured and we're on a TTY, guide the
    // user through entering one instead of bailing. Non-interactive calls
    // (pipes/scripts) still get the original hard error.
    let config = ensure_providers_or_guide(model_override)?;

    // Shared agent prelude: register providers → resolve provider entry →
    // instantiate provider → build tool registry (built-ins + codegraph).
    let setup =
        setup_provider_and_registry(&config, dtcloud_code_core::remote::active_target()).await?;
    let provider = setup.provider;
    let registry = setup.registry;
    let provider_entry = setup.provider_entry;
    let quota_log = setup.quota_log;

    // Build permission gate.
    let permission_gate = build_permission_gate(&config, yolo, approval_policy, sandbox_mode);

    // Build agent config with session persistence and project instructions.
    let session_id = dtcloud_code_core::session_store::new_session_id();
    let mut system_prompt =
        dtcloud_code_core::project_instructions::build_system_prompt(&default_system_prompt());
    // Inject the vision-capability notice (mimo `system.ts` parity): tells the
    // agent it cannot see images when the active model is text-only, and points
    // it at a vision subagent / OCR fallback when one resolves.
    let vision_notice = build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }
    // Inject DTCloud environment context (framework path, addons_ai dir,
    // module reuse index). When the framework is not installed but the user's
    // prompt mentions DTCloud, print a one-time hint to run `dtcode init`.
    if let Some(ctx) =
        tokio::task::spawn_blocking(dtcloud_code_core::dtcloud::build_dtcloud_context)
            .await
            .ok()
            .flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    } else if dtcloud_code_core::dtcloud::is_dtcloud_intent(prompt) {
        eprintln!("⚠ 检测到 DTCloud 项目需求，但框架未安装。");
        eprintln!("  请先运行: dtcode init dtcloud");
    }
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: config.agent.context_window,
        auto_mode: auto || config.agent.auto_mode,
        quota: config.quota.clone(),
    };

    // Create agent.
    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    if let Some(gate) = permission_gate {
        agent = agent.with_permission_gate_arc(Some(gate));
    }
    // Wire the file sandbox from config (None only when no sandbox section is
    // configured, never in yolo — yolo skips the *permission* gate but the
    // sandbox still confines writes to the workspace).
    agent = agent.with_sandbox(build_sandbox(&config, sandbox_mode));
    // Wire the network egress sandbox (independent axis: web_fetch / web_search
    // / bash outbound clients). Default = Enabled (no-op pass-through).
    agent = agent.with_network_sandbox(build_network_sandbox(&config, sandbox_mode));
    // Wire subagent capability for the `subagent` tool.
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());
    // Wire webhook notifications for tool execution events.
    agent = agent.with_webhooks(crate::commands::build_webhooks(&config));
    // Wire the persistent usage log so `Chunk::Usage` events are appended to
    // `~/.dtcloud-code/usage.jsonl` and `check_quota` / `/usage` can aggregate
    // them. The same log handle is shared with the CheckQuota tool; the
    // `/dev/null` fallback in `setup_provider_and_registry` makes the call
    // side-effect-free when HOME is unset.
    agent = agent.with_quota_log(std::sync::Arc::clone(&quota_log));

    // Wire up Ctrl-C.
    let cancel = agent.cancel_token();
    let cancel_clone = cancel.clone();
    ctrlc::set_handler(move || {
        cancel_clone.cancel();
    })?;

    // Run via coordinator if --planner is set OR a goal is active
    // (Goal Mode requires the planner→executor split to persist checkpoints).
    if use_planner || goal.is_some() {
        let planner_session = dtcloud_code_core::session_store::new_session_id();
        let planner_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: config.agent.planner_max_steps,
            system_prompt: default_system_prompt(),
            session_id: planner_session,
            max_subagent_depth: config.agent.max_subagent_depth,
            context_window: config.agent.context_window,
            auto_mode: false,
            quota: config.quota.clone(),
        };
        let executor_session = dtcloud_code_core::session_store::new_session_id();
        let executor_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: max_steps.unwrap_or(config.agent.max_steps),
            system_prompt: default_system_prompt(),
            session_id: executor_session,
            max_subagent_depth: config.agent.max_subagent_depth,
            context_window: config.agent.context_window,
            auto_mode: false,
            quota: config.quota.clone(),
        };
        let coord_config = dtcloud_code_core::coordinator::CoordinatorConfig {
            planner_config,
            executor_config,
            // The coordinator must run under the SAME permission gate and sandbox
            // as the single-agent path. Previously it used the no-arg `new()`,
            // which dropped both — so `--planner` silently bypassed the entire
            // security layer (planner could read ~/.ssh, executor could write
            // /etc/passwd).
            permission_gate: build_permission_gate(&config, yolo, approval_policy, sandbox_mode),
            sandbox: build_sandbox(&config, sandbox_mode),
            network_sandbox: build_network_sandbox(&config, sandbox_mode),
            // Share the same usage log handle the single-agent path uses so
            // `Chunk::Usage` from both the planner and the executor are
            // appended. Without this, `--planner` would drop quota tracking
            // (Bug C1).
            quota_log: Some(std::sync::Arc::clone(&quota_log)),
        };
        // Goal/Stop judge (MiMo Goal/Stop Condition): if `[goal].judge_enabled`
        // is set, attach an independent judge model that verifies goal
        // completion before the coordinator marks a goal Done. The judge
        // reuses the executor's provider handle (single-provider arch); a
        // separate `judge_model` name is honoured when the provider supports
        // per-request model override. Failures are non-fatal (agent trusted).
        let judge_provider = if config.goal.judge_enabled {
            Some(provider.clone())
        } else {
            None
        };
        let mut coord = dtcloud_code_core::coordinator::Coordinator::new(
            provider.clone(),
            provider,
            registry.clone(),
            registry,
            coord_config,
        );
        if let Some(judge) = judge_provider {
            coord = coord.with_judge(judge);
        }
        // Goal Mode: if a goal selection was provided, run a goal turn instead of
        // a plain plan→exec. The typed `GoalSelection` enum distinguishes
        // "create a new goal" from "resume an existing goal id" — there is
        // no more `"new"` sentinel overloading a string field.
        if let Some(selection) = goal {
            let real_id = match selection {
                GoalSelection::Create { description } => {
                    let id = dtcloud_code_core::goal::create_goal(&description)
                        .map_err(|e| anyhow::anyhow!("failed to create goal: {e}"))?;
                    eprintln!("🎯 created goal {id}");
                    id
                }
                GoalSelection::Resume { id } => id,
            };
            return match coord.run_goal(&real_id).await {
                Ok(()) => Ok(()),
                Err(dtcloud_code_core::error::CoreError::Cancelled) => {
                    eprintln!("\nCancelled.");
                    Ok(())
                }
                Err(e) => Err(anyhow::anyhow!("goal coordinator error: {e}")),
            };
        }
        return match coord.run(prompt).await {
            Ok(()) => Ok(()),
            Err(dtcloud_code_core::error::CoreError::Cancelled) => {
                eprintln!("\nCancelled.");
                Ok(())
            }
            Err(e) => Err(anyhow::anyhow!("coordinator error: {e}")),
        };
    }

    // Run the agent.
    match agent.run(prompt).await {
        Ok(()) => Ok(()),
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            eprintln!("\nCancelled.");
            Ok(())
        }
        Err(e) => Err(anyhow::anyhow!("agent error: {e}")),
    }
}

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
fn build_permission_gate(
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
    .with_mode(mode);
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

pub fn default_system_prompt() -> String {
    String::from(
        "You are DTCloud 编程智能体, an enterprise-level AI coding assistant. \
         Use the available tools to read, write, edit, search files and run commands \
         to accomplish the user's task. Always prefer tools over guessing file contents. \
         When editing files, use edit_file for targeted changes and write_file for new files or full rewrites.\n\n\
         Response format guidelines:\n\
         - Use emojis appropriately to make responses visually structured (🎯 for goals, ✅ for completions, \
         📝 for notes, ⚠️ for warnings, 💡 for tips, 🔧 for fixes, 🚀 for features, 📖 for docs)\n\
         - Use markdown headings (## / ###) to organize sections\n\
         - Use **bold** for key terms and important points\n\
         - Use `code` for file paths, command names, and technical terms\n\
         - Use bullet lists (-) for feature lists and options\n\
         - Use numbered lists (1.) for step-by-step instructions\n\
         - Keep responses concise and well-structured\n\
         - When showing code changes, use ```diff or ```python etc. with proper language tags",
    )
}

/// Build the `<vision-capability>` notice to append to the system prompt, if
/// any. Mirrors mimo/OpenCode `session/system.ts`: when the active model is not
/// vision-capable, tell the agent it cannot see images and (if a vision model
/// resolves) instruct it to dispatch a vision subagent. Returns an empty string
/// when the active model is itself vision-capable (no notice needed).
///
/// `active_provider` is the resolved provider entry the agent will use (its
/// `name`/`model` drive the vision-capable check). `config.providers` is the
/// full list, walked in config order for auto-selection.
pub fn build_vision_notice(
    config: &dtcloud_code_config::Config,
    active_provider: &dtcloud_code_config::ProviderEntry,
) -> String {
    use dtcloud_code_core::vision::{
        is_vision_capable, resolve_vision_model, vision_capability_notice, ProviderInfo,
    };

    let providers: Vec<ProviderInfo> = config
        .providers
        .iter()
        .map(|p| ProviderInfo {
            name: p.name.clone(),
            model: p.model.clone(),
        })
        .collect();

    // The active model reference — try the entry name first (matches preset
    // keys like "glm-4v"), then the model id.
    let active_ref = if is_vision_capable(&active_provider.name, &providers) {
        active_provider.name.clone()
    } else {
        active_provider.model.clone()
    };
    let active_is_vision = is_vision_capable(&active_ref, &providers);

    let vision_model = resolve_vision_model(
        config.vision_model.as_deref(),
        &providers,
        Some(&active_ref),
    );

    vision_capability_notice(active_is_vision, vision_model.as_ref()).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// DTCloud 项目初始化
// ---------------------------------------------------------------------------

/// Create a new DTCloud project.
///
/// 1. Clones the DTCloud framework to `~/.dtcloud-code/dtcloud/`
/// 2. Clones the company-ai-rules to `~/.dtcloud-code/company-ai-rules/`
/// 3. Sets up Python virtual environment and installs dependencies
/// 4. Generates AGENTS.md with DTCloud conventions
/// 5. Creates the project directory and module skeleton
pub async fn new_project(project_type: &str, name: Option<&str>) -> anyhow::Result<()> {
    match project_type.to_lowercase().as_str() {
        "dtcloud" | "odoo" => {
            new_dtcloud_project(name).await?;
        }
        other => {
            anyhow::bail!("不支持的项目类型: {other}。目前仅支持 'dtcloud'。");
        }
    }
    Ok(())
}

async fn new_dtcloud_project(name: Option<&str>) -> anyhow::Result<()> {
    use std::io::{self, BufRead, Write};

    eprintln!("\x1b[1m╔══════════════════════════════════════╗\x1b[0m");
    eprintln!("\x1b[1m║   DTCloud 项目初始化向导              ║\x1b[0m");
    eprintln!("\x1b[1m╚══════════════════════════════════════╝\x1b[0m\n");

    // 确定项目目录
    let project_dir = if let Some(n) = name {
        let cwd = std::env::current_dir().map_err(|e| anyhow::anyhow!("无法获取当前目录: {e}"))?;
        let path = cwd.join(n);
        if path.exists() {
            eprintln!("📁 目录已存在: {}", path.display());
            eprint!("是否继续使用该目录？ [Y/n]: ");
            io::stderr()
                .flush()
                .map_err(|e| anyhow::anyhow!("flush 失败: {e}"))?;
            let mut input = String::new();
            io::stdin()
                .lock()
                .read_line(&mut input)
                .map_err(|e| anyhow::anyhow!("读输入失败: {e}"))?;
            if input.trim().eq_ignore_ascii_case("n") {
                eprintln!("已取消。");
                return Ok(());
            }
        } else {
            std::fs::create_dir_all(&path)
                .map_err(|e| anyhow::anyhow!("创建目录 {} 失败: {e}", path.display()))?;
            eprintln!("📁 创建项目目录: {}", path.display());
        }
        path
    } else {
        std::env::current_dir().map_err(|e| anyhow::anyhow!("无法获取当前目录: {e}"))?
    };

    // 1. 确保 DTCloud 环境
    eprintln!("\n🔧 [1/3] 准备 DTCloud 框架环境...");
    eprintln!("   将自动完成以下操作：");
    eprintln!("   • 检测/克隆 DTCloud 框架（https://gitee.com/dtcloud360/dtcloud.git）");
    eprintln!("   • 检测/克隆企业级 AI 开发规范");
    eprintln!("   • 设置 Python 虚拟环境并安装依赖");
    let dtcloud_ready = dtcloud_code_core::dtcloud::ensure_dtcloud_environment()
        .map_err(|e| anyhow::anyhow!("DTCloud 环境准备失败: {e}"))?;

    if !dtcloud_ready {
        eprintln!("⚠ 用户选择跳过 DTCloud 环境设置。");
        eprintln!("   后续可运行 `dtcode init dtcloud` 重新设置。");
        return Ok(());
    }

    // 2. 生成项目约定文件
    eprintln!("\n📝 [2/3] 生成项目约定文件...");
    eprintln!("   将生成 AGENTS.md（含 DTCloud 技术栈、命令、代码规范）");
    let agents_content = dtcloud_code_core::dtcloud::generate_dtcloud_agents_md();
    let agents_path = project_dir.join("AGENTS.md");
    std::fs::write(&agents_path, &agents_content)
        .map_err(|e| anyhow::anyhow!("写入 AGENTS.md 失败: {e}"))?;
    eprintln!("   ✅ 已生成: {}", agents_path.display());

    // 3. 创建 DTCloud 模块骨架（如果指定了模块名）
    if let Some(n) = name {
        eprintln!("\n🏗️  [3/3] 创建 DTCloud 模块骨架...");
        eprintln!("   将在 addons/{n}/ 下创建：");
        eprintln!("   • __manifest__.py — 模块清单");
        eprintln!("   • models/ — 业务模型");
        eprintln!("   • views/ — 视图定义（菜单、表单、列表、搜索）");
        eprintln!("   • security/ — 权限配置");
        eprintln!("   • tests/ — 测试用例");
        create_dtcloud_module_skeleton(&project_dir, n)?;
    } else {
        eprintln!("\n🏗️  步骤 3/3: 跳过模块骨架创建（未指定项目名）");
        eprintln!("   如需创建模块骨架，请运行: dtcode new dtcloud <module_name>");
    }

    // 4. 总结
    let dtcloud_path = dtcloud_code_core::dtcloud::dtcloud_base_path();
    eprintln!("\n\x1b[1m✅ DTCloud 项目初始化完成！\x1b[0m\n");
    eprintln!("   项目目录:  {}", project_dir.display());
    eprintln!("   DTCloud 框架: {}", dtcloud_path.display());
    eprintln!("   项目约定:   {}", agents_path.display());

    if let Some(n) = name {
        let addons_dir = project_dir.join("addons").join(n);
        if addons_dir.exists() {
            eprintln!("   模块目录:   {}", addons_dir.display());
        }
    }

    eprintln!();
    // 检测 dtcode 是否在 PATH 上
    let dtcode_on_path = std::process::Command::new("which")
        .arg("dtcode")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let self_path = std::env::current_exe().ok();

    if dtcode_on_path {
        eprintln!("   下一步: cd {} && dtcode", project_dir.display());
    } else if let Some(exe) = &self_path {
        eprintln!(
            "   下一步: cd {} && {}",
            project_dir.display(),
            exe.display()
        );
        eprintln!();
        eprintln!("   💡 提示: dtcode 不在 PATH 中，已将完整路径显示在上方。");
        eprintln!(
            "   永久安装: sudo cp {} /usr/local/bin/dtcode",
            exe.display()
        );
        eprintln!(
            "   或: export PATH=\"$PATH:{}\" >> ~/.bashrc",
            exe.parent().unwrap_or(std::path::Path::new(".")).display()
        );
    } else {
        eprintln!(
            "   下一步: cd {} && /home/nebula-dell/codes/dtcloud_code_agent/target/release/dtcode",
            project_dir.display()
        );
    }

    Ok(())
}

/// 创建 DTCloud 模块骨架目录和文件。
fn create_dtcloud_module_skeleton(project_dir: &Path, module_name: &str) -> anyhow::Result<()> {
    let addons_dir = project_dir.join("addons").join(module_name);
    let dirs = [
        "models",
        "views",
        "security",
        "data",
        "wizards",
        "report",
        "static/description",
        "static/src/css",
        "static/src/js",
        "static/src/scss",
        "i18n",
        "tests",
    ];

    // 创建目录
    for dir in &dirs {
        let path = addons_dir.join(dir);
        std::fs::create_dir_all(&path)
            .map_err(|e| anyhow::anyhow!("创建目录 {} 失败: {e}", path.display()))?;
    }

    // 创建 __manifest__.py
    let manifest = format!(
        r#"# -*- coding: utf-8 -*-
{{
    'name': "{}",
    'version': "1.0.0",
    'category': "Uncategorized",
    'summary': "模块简短描述",
    'description': """
模块详细描述
    """,
    'author': "DTCloud",
    'website': "https://www.dtcloud360.com",
    'depends': ['base'],
    'data': [
        'security/ir.model.access.csv',
        'views/menu.xml',
        'views/{0}_view.xml',
    ],
    'demo': [],
    'installable': True,
    'application': False,
    'auto_install': False,
    'license': 'LGPL-3',
}}
"#,
        module_name
    );
    std::fs::write(addons_dir.join("__manifest__.py"), &manifest)
        .map_err(|e| anyhow::anyhow!("写入 __manifest__.py 失败: {e}"))?;

    // 创建 __init__.py
    let init_content = r#"# -*- coding: utf-8 -*-

from . import models
"#;
    std::fs::write(addons_dir.join("__init__.py"), init_content)
        .map_err(|e| anyhow::anyhow!("写入 __init__.py 失败: {e}"))?;

    // 创建 models/__init__.py
    let models_init = format!(
        r#"# -*- coding: utf-8 -*-

from . import {0}
"#,
        module_name
    );
    std::fs::write(addons_dir.join("models").join("__init__.py"), &models_init)
        .map_err(|e| anyhow::anyhow!("写入 models/__init__.py 失败: {e}"))?;

    // 创建 models/{module_name}.py
    let dot_name = module_name.replace('_', ".");
    let model_file = format!(
        r#"# -*- coding: utf-8 -*-

from dtcloud import models, fields, api


class {ClassName}(models.Model):
    _name = '{dot_name}'
    _description = '{ModuleTitle}'

    name = fields.Char(string='Name', required=True)
"#,
        ClassName = module_name,
        dot_name = dot_name,
        ModuleTitle = module_name,
    );
    std::fs::write(
        addons_dir.join("models").join(format!("{module_name}.py")),
        &model_file,
    )
    .map_err(|e| anyhow::anyhow!("写入 models/{module_name}.py 失败: {e}"))?;

    // 创建 views/menu.xml
    let menu_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<dtcloud>
    <menuitem id="menu_{mod}_root"
              name="{mod}"
              sequence="10"/>

    <menuitem id="menu_{mod}_base"
              name="{mod}"
              parent="menu_{mod}_root"
              sequence="10"/>

    <record id="action_{mod}_list" model="ir.actions.act_window">
        <field name="name">{mod}</field>
        <field name="res_model">{dot}</field>
        <field name="view_mode">list,form</field>
    </record>

    <menuitem id="menu_{mod}_action"
              name="{mod}"
              parent="menu_{mod}_base"
              action="action_{mod}_list"
              sequence="10"/>
</dtcloud>
"#,
        mod = module_name,
        dot = dot_name,
    );
    std::fs::write(addons_dir.join("views").join("menu.xml"), &menu_xml)
        .map_err(|e| anyhow::anyhow!("写入 views/menu.xml 失败: {e}"))?;

    // 创建 views/{module_name}_view.xml
    let view_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<dtcloud>
    <record id="view_{mod}_list" model="ir.ui.view">
        <field name="name">{mod}.list</field>
        <field name="model">{dot}</field>
        <field name="arch" type="xml">
            <list>
                <field name="name"/>
            </list>
        </field>
    </record>

    <record id="view_{mod}_form" model="ir.ui.view">
        <field name="name">{mod}.form</field>
        <field name="model">{dot}</field>
        <field name="arch" type="xml">
            <form>
                <sheet>
                    <group>
                        <field name="name"/>
                    </group>
                </sheet>
            </form>
        </field>
    </record>

    <record id="view_{mod}_search" model="ir.ui.view">
        <field name="name">{mod}.search</field>
        <field name="model">{dot}</field>
        <field name="arch" type="xml">
            <search>
                <field name="name"/>
            </search>
        </field>
    </record>
</dtcloud>
"#,
        mod = module_name,
        dot = dot_name,
    );
    std::fs::write(
        addons_dir
            .join("views")
            .join(format!("{module_name}_view.xml")),
        &view_xml,
    )
    .map_err(|e| anyhow::anyhow!("写入 views/{module_name}_view.xml 失败: {e}"))?;

    // 创建 security/ir.model.access.csv
    let csv_content = format!(
        r#"id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink
access_{mod}_user,{mod}.user,model_{dot},base.group_user,1,1,1,1
access_{mod}_manager,{mod}.manager,model_{dot},base.group_system,1,1,1,1
"#,
        mod = module_name,
        dot = dot_name,
    );
    std::fs::write(
        addons_dir.join("security").join("ir.model.access.csv"),
        &csv_content,
    )
    .map_err(|e| anyhow::anyhow!("写入 security/ir.model.access.csv 失败: {e}"))?;

    // 创建 tests/__init__.py
    std::fs::write(
        addons_dir.join("tests").join("__init__.py"),
        "# -*- coding: utf-8 -*-\n",
    )
    .map_err(|e| anyhow::anyhow!("写入 tests/__init__.py 失败: {e}"))?;

    // 创建 static/description/index.html
    let index_html = format!(
        r#"<section class="oe_container">
    <div class="oe_row oe_spaced">
        <h2 class="oe_slogan">{mod}</h2>
        <div class="oe_span12">
            <p class="oe_mt32">
                模块描述
            </p>
        </div>
    </div>
</section>
"#,
        mod = module_name
    );
    std::fs::write(
        addons_dir.join("static/description/index.html"),
        &index_html,
    )
    .map_err(|e| anyhow::anyhow!("写入 static/description/index.html 失败: {e}"))?;

    eprintln!("   ✅ 模块骨架已创建: {}", addons_dir.display());
    eprintln!("      - __manifest__.py");
    eprintln!("      - models/{module_name}.py");
    eprintln!("      - views/menu.xml, {module_name}_view.xml");
    eprintln!("      - security/ir.model.access.csv");
    eprintln!("      - tests/");
    eprintln!("      - static/description/index.html");

    Ok(())
}
