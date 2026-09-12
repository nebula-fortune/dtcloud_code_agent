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
        compat: provider_entry.compat.clone(),
        // Bug C2: when the user wrote a short alias in `[[providers]]` (e.g.
        // `model_alias = "claude-3-5-sonnet"` while the wire model is
        // `claude-3-5-sonnet-20240620`), plumb it through so the provider
        // can expose it via `Provider::short_alias()` and `check_quota`
        // matches the user's `[quota.<name>]` lookup key.
        model_alias: provider_entry.model_alias.clone(),
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| anyhow::anyhow!("provider init failed: {e}"))?;
    let primary: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> =
        std::sync::Arc::from(provider);

    // ── FallbackProvider 注入（阶段 9：全链路单点覆盖）──
    //
    // 当配置了多个 provider 时，把首选 + 备选包成 FallbackProvider，让降级链
    // 对 chat/serve/feishu/wecom/task_run 所有命令透明生效。Agent 持有的仍是
    // `Arc<dyn Provider>`——降级链作为 Provider trait 实现者透明注入，agent
    // loop 一行都不用改。
    //
    // 防误杀：FallbackProvider 内部按 ProviderErrorKind 决策——能力问题换模型 +
    // 写能力卡，瞬态错误（限流/网络/商汤窗口耗尽）换模型但不写能力卡，配置
    // 错误告警用户。详见 `provider_fallback.rs`。
    //
    // context_windows：从 preset 能力卡取（拿不到则 0=未知，保守允许）。
    let provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> =
        if config.providers.len() > 1 {
            // 构造降级链：首选（已实例化）+ 其余备选（按配置顺序实例化）
            let mut chain = vec![std::sync::Arc::clone(&primary)];
            let mut ctx_windows =
                vec![
                    dtcloud_code_core::capabilities::preset_capabilities(&provider_entry.model)
                        .map(|c| c.context_window)
                        .unwrap_or(0),
                ];
            for entry in &config.providers {
                // 跳过首选（已加入）
                if entry.name == provider_entry.name {
                    continue;
                }
                let cfg = dtcloud_code_core::provider::ProviderConfig {
                    name: entry.name.clone(),
                    kind: entry.kind.clone(),
                    base_url: entry.base_url.clone(),
                    model: entry.model.clone(),
                    api_key: entry.api_key.clone(),
                    api_key_env: entry.api_key_env.clone(),
                    extra: entry.extra.clone(),
                    model_alias: entry.model_alias.clone(),
                    compat: entry.compat.clone(),
                };
                match dtcloud_code_core::provider::new_provider(cfg) {
                    Ok(p) => {
                        let ctx =
                            dtcloud_code_core::capabilities::preset_capabilities(&entry.model)
                                .map(|c| c.context_window)
                                .unwrap_or(0);
                        chain.push(std::sync::Arc::from(p));
                        ctx_windows.push(ctx);
                    }
                    Err(e) => {
                        // 备选 provider 构造失败不致命——跳过它，只用能构造成功的
                        tracing::warn!(
                            provider = %entry.name,
                            error = %e,
                            "备选 provider 构造失败，已从降级链移除"
                        );
                    }
                }
            }
            if chain.len() > 1 {
                tracing::info!(
                    chain_len = chain.len(),
                    "降级链已启用：{} 个 provider",
                    chain.len()
                );
                let fp = dtcloud_code_core::provider_fallback::FallbackProvider::new(
                    chain,
                    ctx_windows,
                    dtcloud_code_core::provider_fallback::FallbackConfig {
                        // 从 config 侧的 [fallback] 段读取（阶段 10 新增）。
                        // config 侧 FallbackConfig 和 core 侧同名但不同类型——
                        // 这里逐字段转换，避免类型混淆。
                        enabled: config.fallback.enabled,
                        circuit_threshold: config.fallback.circuit_threshold,
                        circuit_cooldown_secs: config.fallback.circuit_cooldown_secs,
                    },
                );
                std::sync::Arc::new(fp)
            } else {
                // 只有一个 provider 能构造成功——退化为透传
                primary
            }
        } else {
            // 单 provider 配置——不需要降级链
            primary
        };

    // Build tool registry with all built-ins + codegraph tools.
    // 档A remote workspace: when --remote is active, the global target attaches
    // to the Bash tool instance so its commands route over SSH. Other tools
    // still operate locally (the intentional档A scope).
    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins(remote, config.permissions.bash_safe_env) {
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

    Ok(ProviderSetup {
        provider,
        registry,
        provider_entry: provider_entry.clone(),
        quota_log,
        capability_candidates,
        capability_log,
        _mcp_runtime: mcp_runtime,
    })
}
