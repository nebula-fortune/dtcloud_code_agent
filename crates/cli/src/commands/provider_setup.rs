//! Provider 配置引导与注册（从 `commands/mod.rs` 拆出）。

use super::plugin_tools;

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
    // `[telemetry]` 进程级初始化统一入口：run/chat/serve/feishu/wecom/webui
    // 等全部走本漏斗，agent turn 之外的轻量命令也一并覆盖（emission 只在
    // turn 循环发生）。默认关；任何失败静默降级。
    dtcloud_code_core::telemetry::init(&config.telemetry);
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
    // Display the OS-correct credentials path; show Unix permission hint only
    // when chmod is meaningful (Unix). On Windows the path comes from
    // %USERPROFILE% and the file gets default ACL.
    let cred_path_display = dtcloud_code_config::credentials::credentials_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| match std::env::var("USERPROFILE") {
            Ok(up) if !up.is_empty() => format!("{up}\\.dtcloud-code\\credentials"),
            _ => "~/.dtcloud-code/credentials".to_string(),
        });
    let mode_hint = if cfg!(unix) { "（权限 0600）" } else { "" };
    eprintln!("  输入后将保存到 \x1b[36m{cred_path_display}\x1b[0m{mode_hint}，以后自动加载。");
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
    /// 能力漏斗的候选能力卡（阶段 20）。由已配置 provider 映射到
    /// `preset_capabilities` 构造。各命令工厂通过 `with_capability_candidates`
    /// 注入 agent，让阶段 14 的 turn 级能力漏斗路由真正生效。
    pub capability_candidates: Vec<(String, dtcloud_code_core::capabilities::ModelCapabilities)>,
    /// 能力数据采集日志 handle（阶段 20）。各命令工厂通过 `with_capability_log`
    /// 注入 agent，让阶段 15 的 turn 结束采集真正生效。None = 不采集。
    pub capability_log: Option<std::sync::Arc<dtcloud_code_core::capability_log::CapabilityLog>>,
    /// MCP 按需披露目录（[mcp].on_demand 折叠生效时 Some）。各命令工厂通过
    /// `AgentAssembly::mcp_disclosure` 注入 agent——请求装配追加已启用工具
    /// 的 schema，dispatch 对未启用调用返回引导错误。
    pub mcp_disclosure: Option<std::sync::Arc<dtcloud_code_core::mcp_disclosure::McpDisclosure>>,
    /// Code Mode 句柄（[codemode].enabled 且白名单非空时 Some）。各命令
    /// 工厂经 `AgentAssembly::codemode` 透传——assemble_agent 注入 gate。
    pub codemode: Option<dtcloud_code_tool_codemode::CodeModeHandle>,
    /// 有效上下文窗口（token 数）：`config.agent.context_window` 显式值优先，
    /// 否则回填激活 provider 的窗口。驱动 auto-compaction 与工具输出截断。
    /// 各命令工厂构建 `AgentConfig.context_window` 时必须用本值而非裸
    /// `config.agent.context_window`（后者默认 0 = 压缩永不触发）。
    pub effective_context_window: u32,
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
    // echo：e2e / 本地联调用（配置显式 kind="echo" 才选中，正常配置不经过）。
    dtcloud_code_provider_echo::register();

    // ── FallbackProvider 注入（阶段 9：全链路单点覆盖）──
    //
    // 装配收敛在 core 的 build_provider_with_fallback（CLI/Desktop 共用）：
    // 首选 + 备选包成 FallbackProvider，降级链对 chat/serve/feishu/wecom/
    // task_run 所有命令透明生效。Agent 持有的仍是 `Arc<dyn Provider>`——
    // 降级链作为 Provider trait 实现者透明注入，agent loop 一行都不用改。
    //
    // 防误杀：FallbackProvider 内部按 ProviderErrorKind 决策——能力问题换模型 +
    // 写能力卡，瞬态错误（限流/网络/商汤窗口耗尽）换模型但不写能力卡，配置
    // 错误告警用户。详见 `provider_fallback.rs`。
    let (provider, provider_entry): (std::sync::Arc<dyn dtcloud_code_core::provider::Provider>, _) =
        dtcloud_code_core::provider_fallback::build_provider_with_fallback(config)
            .map_err(|e| anyhow::anyhow!("provider init failed: {e}"))?;

    // Build tool registry with all built-ins + codegraph tools.
    // 档A remote workspace: when --remote is active, the global target attaches
    // to the Bash tool instance so its commands route over SSH. Other tools
    // still operate locally (the intentional档A scope).
    let mut registry = dtcloud_code_core::tool::Registry::new();
    // OS 沙箱（`[sandbox].os`，一期 Linux）：非法取值 fail-closed 回落关闭并
    // 记 warning；非 Linux 平台 from_config 恒返回 None。
    if !config.sandbox.os.trim().is_empty()
        && dtcloud_code_core::os_sandbox::OsSandboxMode::parse(&config.sandbox.os).is_none()
    {
        tracing::warn!(
            value = %config.sandbox.os,
            "[sandbox].os 取值非法，OS 沙箱已回落关闭（可选：off/read_only/workspace_write）"
        );
    }
    let os_sandbox_policy =
        dtcloud_code_core::os_sandbox::OsSandboxPolicy::from_config(&config.sandbox)
            .map(std::sync::Arc::new);
    for tool in dtcloud_code_tool_builtin::all_builtins_scoped(
        remote,
        config.permissions.bash_safe_env,
        os_sandbox_policy,
        config.sandbox.trash_rm,
    ) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    // ── Code Mode（[codemode].enabled，默认关）──
    // 只读工具白名单桥进 QuickJS 沙箱（reports/codemode-research 切片 1-2）。
    // 置于 MCP 块之前:MCP 的迟到挂载 spawn 需要捕获本句柄回灌。
    let codemode = if config.codemode.enabled {
        match dtcloud_code_tool_codemode::CodeModeTool::build(&registry, &config.codemode) {
            Some((tool, handle)) => {
                registry.register(tool);
                eprintln!(
                    "[codemode] enabled: {} read-only tools bridged ({})",
                    handle.bridged_count(),
                    handle.bridged_names().join(", ")
                );
                Some(handle)
            }
            None => {
                eprintln!("[codemode] enabled but no whitelisted read-only tools found in registry; skipping");
                None
            }
        }
    } else {
        None
    };
    let mut mcp_runtime = plugin_tools::connect(config).await;
    // ── MCP 按需披露分支（[mcp].on_demand）──
    // 折叠：MCP 工具不进 registry，收进披露目录；registry 只注册内置
    // `mcp_tools` 入口（search/list/enable）。未折叠：保持全量注册。
    //
    // 慢 server（deadline 内未连上）：auto/always 强制折叠——目录允许
    // 迟到挂载,首个 turn 不被阻塞（对齐 pi v0.99.2「首 prompt 不等 MCP
    // 连接」）；off 保持严格全量注册语义,迟到者跳过并告警。
    let has_pending = !mcp_runtime.pending.is_empty();
    let fold = plugin_tools::should_disclose(config, mcp_runtime.tools.len())
        || (has_pending && config.mcp.on_demand_mode() != "off");
    let mcp_disclosure = if fold {
        let disclosure = mcp_runtime.take_disclosure_forced();
        if has_pending {
            let names = mcp_runtime.pending.names.join(", ");
            eprintln!(
                "[mcp] server(s) still connecting after {}s ({}); continuing in background — tools attach to the mcp_tools catalog when ready",
                config.mcp.startup_timeout_seconds, names
            );
            let mut pending = std::mem::take(&mut mcp_runtime.pending);
            let late_disclosure = std::sync::Arc::clone(&disclosure);
            let late_codemode = codemode.clone();
            let include_mcp = config.codemode.include_mcp;
            tokio::spawn(async move {
                let attached = pending.drain_into(&late_disclosure).await;
                if include_mcp {
                    if let Some(handle) = late_codemode {
                        let n = handle.attach_mcp(attached);
                        if n > 0 {
                            eprintln!("[codemode] attached {n} late MCP tools in background");
                        }
                    }
                }
            });
        }
        eprintln!(
            "[mcp] on-demand disclosure: {} tools folded behind `mcp_tools` ([mcp].on_demand = {})",
            disclosure.len(),
            config.mcp.on_demand
        );
        registry.register(dtcloud_code_core::mcp_disclosure::McpTools::boxed(
            std::sync::Arc::clone(&disclosure),
        ));
        Some(disclosure)
    } else {
        if has_pending {
            eprintln!(
                "[mcp] slow server(s) skipped: {} ([mcp].on_demand=off keeps eager registration; switch to auto/always for background attach)",
                mcp_runtime.pending.names.join(", ")
            );
        }
        for tool in &mcp_runtime.tools {
            registry.register(tool.clone());
        }
        None
    };
    // 切片 4:MCP 桥([codemode].include_mcp,默认关)——披露目录的工具
    // 挂进沙箱,模型可在脚本里直接调 tools.mcp__<server>__<tool>(args);
    // schema 不再占请求目录,发现靠预算目录 + 脚本内 searchTools。
    if let (true, Some(handle), Some(disclosure)) =
        (config.codemode.include_mcp, &codemode, &mcp_disclosure)
    {
        let n = handle.attach_mcp(disclosure.catalog());
        eprintln!("[codemode] attached {n} MCP tools from the on-demand catalog");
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
    let quota_log_path = dtcloud_code_core::util::dtcloud_data_dir()
        .map(|dir| dir.join("usage.jsonl"))
        .unwrap_or_else(|| {
            tracing::warn!("$HOME unset; quota tracking disabled (writing to /dev/null)");
            std::path::PathBuf::from("/dev/null")
        });
    let quota_log =
        std::sync::Arc::new(dtcloud_code_core::quota_log::UsageLog::open(quota_log_path));
    registry.register(std::sync::Arc::new(
        dtcloud_code_tool_builtin::CheckQuota::new(
            std::sync::Arc::new(config.quota.clone()),
            std::sync::Arc::clone(&quota_log),
        ),
    ));
    let registry = std::sync::Arc::new(registry);

    // ── 构造能力漏斗候选能力卡（阶段 20）──
    // 从已配置 provider 映射到 preset_capabilities，让阶段 14 的 turn 级
    // 能力漏斗路由真正生效（无候选时漏斗退化为用默认 provider）。
    let capability_candidates: Vec<(String, dtcloud_code_core::capabilities::ModelCapabilities)> =
        config
            .providers
            .iter()
            .filter_map(|p| {
                dtcloud_code_core::capabilities::preset_capabilities(&p.model)
                    .map(|c| (p.name.clone(), c))
            })
            .collect();

    // ── 阶段 41：候选能力卡日志摘要（启动时可见候选模型 + 能力概览）──
    // 让用户在启动时就知道能力漏斗的候选池：哪些模型有能力卡、各自的
    // tier/vision/tool/cost，以及哪些 provider 因缺 preset 能力卡被漏斗
    // 忽略。仅在 router_enabled 或多 provider（降级链）时输出，避免单
    // provider 默认场景刷屏。
    let n_models = config.providers.len();
    if config.capabilities.router_enabled || n_models > 1 {
        let with_caps = capability_candidates.len();
        let without_caps: Vec<&str> = config
            .providers
            .iter()
            .filter(|p| dtcloud_code_core::capabilities::preset_capabilities(&p.model).is_none())
            .map(|p| p.name.as_str())
            .collect();
        tracing::info!(
            candidates = with_caps,
            total_providers = n_models,
            router_enabled = config.capabilities.router_enabled,
            fallback_enabled = config.fallback.enabled,
            "能力漏斗候选池已构造",
        );
        for (name, caps) in &capability_candidates {
            tracing::info!(
                model = %name,
                tier = %caps.max_tier,
                vision = caps.hard.vision,
                tool_use = caps.hard.tool_use,
                reasoning = caps.hard.reasoning,
                long_context = caps.hard.long_context,
                context_window = caps.context_window,
                cost_tier = caps.cost_tier,
                reliability = caps.reliability,
                "  候选能力卡",
            );
        }
        if !without_caps.is_empty() {
            tracing::warn!(
                models = ?without_caps,
                "这些 provider 无 preset 能力卡——能力漏斗对它们退化为默认（不影响降级链使用）",
            );
        }
    }

    // ── 构造 capability_log handle（阶段 20）──
    // 路径与 quota_log 同目录：~/.dtcloud-code/capability_log.jsonl。
    // 只在 calibration_enabled=true 或 router_enabled=true 时构造（采集有意义），
    // 否则 None（保持旧行为，不采集）。
    let capability_log: Option<std::sync::Arc<dtcloud_code_core::capability_log::CapabilityLog>> =
        if config.capabilities.calibration_enabled || config.capabilities.router_enabled {
            let path = dtcloud_code_core::util::dtcloud_data_dir()
                .map(|dir| dir.join("capability_log.jsonl"))
                .unwrap_or_else(|| {
                    tracing::warn!(
                        "$HOME unset; capability logging disabled (writing to /dev/null)"
                    );
                    std::path::PathBuf::from("/dev/null")
                });
            Some(std::sync::Arc::new(
                dtcloud_code_core::capability_log::CapabilityLog::open(path),
            ))
        } else {
            None
        };

    // 回填有效上下文窗口：用户显式配置优先，否则取激活 provider 的窗口。
    // 此前所有命令都用裸 config.agent.context_window（默认 0），auto-compaction
    // 永不触发——长对话上下文无限膨胀的根因。
    let effective_context_window = if config.agent.context_window > 0 {
        config.agent.context_window
    } else {
        dtcloud_code_config::resolve_active_context_window(config).unwrap_or(0)
    };

    Ok(ProviderSetup {
        provider,
        registry,
        provider_entry,
        quota_log,
        capability_candidates,
        capability_log,
        mcp_disclosure,
        codemode,
        effective_context_window,
        _mcp_runtime: mcp_runtime,
    })
}
