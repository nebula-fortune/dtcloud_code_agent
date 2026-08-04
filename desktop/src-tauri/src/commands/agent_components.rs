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
        if plugin.r#type == "stdio" && !plugin.command.is_empty() {
            if !mcp_servers.iter().any(|s| s.name == plugin.name) {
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

    // 检查 DTCloud 框架状态
    if !dtcloud_code_core::dtcloud::detect_dtcloud() {
        return Err("⚠ DTCloud 框架未安装。\n\n\
                     请使用 `setup_dtcloud_framework` 命令配置：\n\
                     - 已有框架：调用 setup_dtcloud_framework(mode=\"config\", path=\"...\") 指定框架路径\n\
                     - 自动安装：调用 setup_dtcloud_framework(mode=\"auto\")\n\
                     - 暂时跳过：调用 setup_dtcloud_framework(mode=\"skip\")\n\n\
                     跳过模式不影响普通代码编辑，但 DTCloud 模块开发功能不可用。".into());
    }

    // 自动搭建 DTCloud 开发环境
    // 1. 确保 addons_ai 目录存在
    dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir();

    // 2. 确保 venv 就绪（如果缺失则自动搭建）
    let dtcloud_path = dtcloud_code_core::dtcloud::dtcloud_base_path();
    let venv_path = dtcloud_path.join(".venv");
    if !venv_path.join("bin").join("python").exists() {
        let _ = dtcloud_code_core::dtcloud::setup_dtcloud_environment(&dtcloud_path);
    }

    // 3. 检查 PostgreSQL 状态（不自动安装，由前端通过 setup_dtcloud_database 处理）
    let db_status = dtcloud_code_core::dtcloud::detect_database();
    if !db_status.is_ready() {
        let mut msg = "⚠ PostgreSQL 数据库未就绪。\n\n".to_string();
        if !db_status.psql_available {
            msg.push_str("未检测到 PostgreSQL。\n");
            msg.push_str("请使用 `setup_dtcloud_database` 命令配置：\n");
            msg.push_str(
                "- 已有数据库：调用 setup_dtcloud_database(mode=\"config\", ...) 填写连接信息\n",
            );
            msg.push_str("- 自动安装：调用 setup_dtcloud_database(mode=\"auto\")\n");
            msg.push_str("- 暂时跳过：调用 setup_dtcloud_database(mode=\"skip\")\n\n");
            msg.push_str("跳过模式不影响代码浏览，但模块安装/更新功能不可用。");
        } else if !db_status.service_running {
            msg.push_str("PostgreSQL 已安装但服务未运行，请启动服务后重试。");
        } else if !db_status.user_exists || !db_status.database_exists {
            msg.push_str(&format!(
                "数据库用户 '{}' 或数据库 '{}' 不存在。\n",
                "dtcloud", "dtcloud_dev"
            ));
            msg.push_str("请使用 setup_dtcloud_database(mode=\"auto\") 自动创建，");
            msg.push_str("或手动执行：\n");
            msg.push_str("  sudo -u postgres createuser --createdb dtcloud\n");
            msg.push_str(
                "  sudo -u postgres psql -c \"ALTER USER dtcloud WITH PASSWORD 'dtcloud';\"\n",
            );
            msg.push_str("  sudo -u postgres createdb -O dtcloud dtcloud_dev");
        }
        return Err(msg);
    }

    *initialized = true;
    Ok(())
}
