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

