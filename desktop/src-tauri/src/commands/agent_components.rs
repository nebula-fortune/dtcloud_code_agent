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

    // 与 CLI 共用同一装配点：首选失败时降级链自动切备选（瞬态错误/限流/
    // 网关故障不再直接把整轮对话打死）。此前 desktop 裸用单个 provider，
    // 网关一次抖动就是一轮"半天不回复"。
    let (provider, _entry) =
        dtcloud_code_core::provider_fallback::build_provider_with_fallback(&config)?;
    let provider: Arc<dyn dtcloud_code_core::provider::Provider> = provider;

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

/// 按**工作根**取（或构建）工具注册表。
///
/// 工具实例的工作根在建注册表时就固化了（`Tool::execute` 没有上下文参数），所以
/// 一个注册表只能服务一个根。这里按根缓存：实际只有 1–2 个根（项目目录 + 各
/// 会话的 worktree），MCP 注册也只在首次建该根时发生。
///
/// 空路径键代表「没有 worktree，直接用项目目录」——与启动时缓存的那份同义。
pub async fn registry_for_root(
    state: &tauri::State<'_, AppState>,
    root: Option<Arc<std::path::PathBuf>>,
) -> Result<Arc<dtcloud_code_core::tool::Registry>, String> {
    let key = root
        .as_deref()
        .map(|path| path.to_path_buf())
        .unwrap_or_default();
    if let Some(cached) = state.registries.lock().await.get(&key) {
        return Ok(Arc::clone(cached));
    }

    let config = dtcloud_code_config::loader::load_or_auto(None);
    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins_with_workspace_root(
        None,
        config.permissions.bash_safe_env,
        None,
        false,
        root.clone(),
    ) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools_with_workspace_root(root) {
        registry.register(tool);
    }
    register_mcp_tools(&state.mcp_manager, &mut registry).await;

    let registry = Arc::new(registry);
    state
        .registries
        .lock()
        .await
        .insert(key, Arc::clone(&registry));
    Ok(registry)
}

/// 启动 MCP 服务器并将其工具注册到 Registry。
///
/// 与 CLI 装配面（`plugin_tools::connect`）走同一个信任闸门
/// `trust::gate_mcp_servers`：不受信工作区里项目层贡献的 `mcp_servers` 不启动，
/// 每条 server 自带「能否使用父进程敏感变量」的判定。此前这里直接拿合并后的
/// 配置启动——桌面端打开一个不受信的仓库，仓库配置里声明的命令就会跑起来，
/// `env` 里的 `${OPENAI_API_KEY}` 也会原样展开交给它。
async fn register_mcp_tools(
    mcp_manager: &Mutex<dtcloud_code_plugin::process::McpProcessManager>,
    registry: &mut dtcloud_code_core::tool::Registry,
) {
    // 配置、用户层、信任列表都是同步文件读取，整体放 spawn_blocking。
    let gated = tokio::task::spawn_blocking(|| {
        let config = dtcloud_code_config::loader::load_or_auto(None);
        let user_layer = dtcloud_code_config::loader::load_user_layer();
        let status = std::env::current_dir().map_or(
            dtcloud_code_config::trust::TrustStatus::Untrusted,
            |cwd| {
                dtcloud_code_config::trust::trust_status_with(
                    &cwd,
                    &dtcloud_code_config::trust::trusted_paths(),
                )
            },
        );
        dtcloud_code_config::trust::gate_mcp_servers(status, &config, Some(&user_layer))
    })
    .await;
    let gated = match gated {
        Ok(gated) => gated,
        Err(error) => {
            eprintln!("[mcp] 信任门控装配失败，本次不启动任何 MCP server: {error}");
            return;
        }
    };

    // `[[plugins]]` 只接 stdio 形态，且不与 mcp_servers 重名（与既有行为一致）。
    let server_names: std::collections::HashSet<String> = gated
        .servers
        .iter()
        .map(|spec| spec.entry.name.clone())
        .collect();
    let specs: Vec<dtcloud_code_config::trust::McpServerSpec> = gated
        .servers
        .into_iter()
        .chain(gated.plugins.into_iter().filter(|spec| {
            spec.entry.transport == "stdio"
                && !spec.entry.command.is_empty()
                && !server_names.contains(&spec.entry.name)
        }))
        .collect();

    if specs.is_empty() {
        return;
    }

    let mut manager = mcp_manager.lock().await;
    for spec in &specs {
        let server = &spec.entry;
        match manager
            .spawn(
                &server.name,
                &server.command,
                &server.args,
                &server.env,
                spec.parent_secrets,
            )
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

/// 模型切换后重建 provider + registry（会话 ID 保留，当前会话下一条消息
/// 即走新模型）。此前 switch_model 只写 config.toml + 发事件，进程内缓存
/// 的 provider 实例永不重建——显示切了、实际对话仍走旧模型。
pub(crate) async fn rebuild_agent_components(
    state: &tauri::State<'_, AppState>,
) -> Result<(), String> {
    let (provider, registry) = build_agent_components(&state.mcp_manager).await?;
    *state.provider.lock().await = Some(provider);
    *state.registry.lock().await = Some(registry);
    Ok(())
}

/// 初始化 provider + registry（首次调用时自动触发）。
pub(crate) async fn ensure_initialized(state: &State<'_, AppState>) -> Result<(), String> {
    let mut initialized = state.initialized.lock().await;
    if *initialized {
        return Ok(());
    }

    let (provider, registry) = build_agent_components(&state.mcp_manager).await?;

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
