//! Agent 组件初始化（内部 helper）。

use crate::commands::state::AppState;
use std::sync::Arc;
use tauri::State;
use tokio::sync::Mutex;

/// 加载配置 + 注册 provider + 构建 provider handle 和工具注册表。
///
/// 抽取自 ensure_initialized / run_solo_planning / task_create /
/// subagent_run / code_completion / code_review / figma_to_code /
/// spec_generate / dtcloud_create_module 等命令中重复的初始化逻辑。
/// 任何需要创建 Agent 的命令都应调用此函数而非内联重复。
pub(crate) async fn build_agent_components(
    mcp_manager: &Mutex<dtcloud_code_plugin::process::McpProcessManager>,
) -> Result<
    (
        Arc<dyn dtcloud_code_core::provider::Provider>,
        Arc<dtcloud_code_core::tool::Registry>,
    ),
    String,
> {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    if config.providers.is_empty() {
        return Err("未配置 API key。请设置 DEEPSEEK_API_KEY 环境变量。".into());
    }

    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or("没有可用的 provider")?;

    let provider_cfg = dtcloud_code_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key: provider_entry.api_key.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
        model_alias: None,
        compat: None,
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| format!("provider 初始化失败: {e}"))?;
    let provider: Arc<dyn dtcloud_code_core::provider::Provider> = Arc::from(provider);

    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins(None, config.permissions.bash_safe_env) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }

    // 注册 MCP 工具（在包装为 Arc 之前）——确保所有 agent 构建路径
    // （主聊天 / SOLO 规划 / 子代理 / 后台任务）都能使用 MCP 工具。
    register_mcp_tools(mcp_manager, &mut registry).await;

    let registry = Arc::new(registry);

    Ok((provider, registry))
}

/// 启动 MCP 服务器并将其工具注册到 Registry。
async fn register_mcp_tools(
    mcp_manager: &Mutex<dtcloud_code_plugin::process::McpProcessManager>,
    registry: &mut dtcloud_code_core::tool::Registry,
) {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    let mut mcp_servers = config.mcp_servers.clone();

    // 合并 config.toml 中的 plugins 为 MCP servers
    for plugin in &config.plugins {
        if plugin.r#type == "stdio"
            && !plugin.command.is_empty()
            && !mcp_servers.iter().any(|s| s.name == plugin.name)
        {
            mcp_servers.push(dtcloud_code_config::McpServerEntry {
                name: plugin.name.clone(),
                transport: "stdio".to_string(),
                command: plugin.command.clone(),
                args: plugin.args.clone(),
                env: plugin.env.clone(),
                url: plugin.url.clone(),
                headers: plugin.headers.clone(),
                call_timeout_seconds: plugin.call_timeout_seconds,
                inherit_parent_env: plugin.inherit_parent_env,
            });
        }
    }

    if mcp_servers.is_empty() {
        return;
    }

    let mut manager = mcp_manager.lock().await;
    for server in &mcp_servers {
        match manager
            .spawn(&server.name, &server.command, &server.args, &server.env)
            .await
        {
            Ok(tools) => {
                for tool in tools {
                    registry.register(tool);
                }
            }
            Err(e) => {
                eprintln!("[mcp] 跳过 {}: {}", server.name, e);
            }
        }
    }
}

/// 初始化 provider + registry（首次调用时自动触发）。
pub(crate) async fn ensure_initialized(state: &State<'_, AppState>) -> Result<(), String> {
    let mut initialized = state.initialized.lock().await;
    if *initialized {
        return Ok(());
    }

    let config = dtcloud_code_config::loader::load_or_auto(None);
    if config.providers.is_empty() {
        return Err("未配置 API key。请设置 DEEPSEEK_API_KEY 环境变量。".into());
    }

    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or("没有可用的 provider")?;

    let provider_cfg = dtcloud_code_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key: provider_entry.api_key.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
        model_alias: None,
        compat: None,
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| format!("provider 初始化失败: {e}"))?;
    let provider: Arc<dyn dtcloud_code_core::provider::Provider> = Arc::from(provider);

    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins(None, config.permissions.bash_safe_env) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }

    // 注册 MCP 工具（在包装为 Arc 之前）
    register_mcp_tools(&state.mcp_manager, &mut registry).await;

    let registry = Arc::new(registry);

    *state.provider.lock().await = Some(provider);
    *state.registry.lock().await = Some(registry);
    *state.session_id.lock().await = dtcloud_code_core::session_store::new_session_id();

    // DTCloud 环境是可选能力，不是全局硬前置：
    // 框架未安装 / PostgreSQL 未就绪都不阻塞聊天（任何项目都可正常使用），
    // 只在检测到 DTCloud 时做 best-effort 的环境准备并给出警告；
    // 真正需要数据库/框架的操作由专属命令（setup_dtcloud_framework /
    // setup_dtcloud_database / dtcloud_validate 等）执行时按需检查。
    if dtcloud_code_core::dtcloud::detect_dtcloud() {
        // 1. 确保 addons_ai 目录存在
        dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir();

        // 2. 确保 venv 就绪（如果缺失则自动搭建，best-effort 不报错）
        let dtcloud_path = dtcloud_code_core::dtcloud::dtcloud_base_path();
        let venv_path = dtcloud_path.join(".venv");
        if !venv_path.join("bin").join("python").exists() {
            let _ = dtcloud_code_core::dtcloud::setup_dtcloud_environment(&dtcloud_path);
        }

        // 3. 数据库未就绪仅警告（DTCloud 模块安装/更新不可用，普通编码不受影响）
        if !dtcloud_code_core::dtcloud::detect_database().is_ready() {
            eprintln!("[dtcloud] PostgreSQL 未就绪：DTCloud 模块安装/更新功能不可用");
        }
    }

    *initialized = true;
    Ok(())
}
