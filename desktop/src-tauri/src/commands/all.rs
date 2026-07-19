//! Tauri 后端命令：文件操作 + AI 聊天（接入 dtcloud-code-core）。

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Mutex;

#[derive(Serialize, Deserialize, Clone)]
pub struct FileNode {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    pub id: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ToolEvent {
    pub event_type: String,
    pub data: String,
}

/// 全局状态：持有构建 agent 的组件（provider + registry + config）。
///
/// 不持有 agent 本身——agent 每次 chat_send 时重建，
/// 因为 `with_chunk_sender` 只能在构建时设置。
pub struct AppState {
    pub provider: Mutex<Option<Arc<dyn dtcloud_code_core::provider::Provider>>>,
    pub registry: Mutex<Option<Arc<dtcloud_code_core::tool::Registry>>>,
    pub session_id: Mutex<String>,
    pub initialized: Mutex<bool>,
    pub mcp_manager: Mutex<dtcloud_code_plugin::process::McpProcessManager>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            provider: Mutex::new(None),
            registry: Mutex::new(None),
            session_id: Mutex::new(String::new()),
            initialized: Mutex::new(false),
            mcp_manager: Mutex::new(dtcloud_code_plugin::process::McpProcessManager::new()),
        }
    }
}

// ---------------------------------------------------------------------------
// 文件操作命令
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn list_directory(path: String) -> Result<Vec<FileNode>, String> {
    let path = Path::new(&path);
    if !path.is_dir() {
        return Err(format!("不是目录: {}", path.display()));
    }

    let mut nodes: Vec<FileNode> = Vec::new();
    let entries = std::fs::read_dir(path).map_err(|e| format!("读取目录失败: {e}"))?;

    for entry in entries.flatten() {
        let file_type = entry.file_type().ok();
        let name = entry.file_name().to_string_lossy().to_string();

        if name.starts_with('.') {
            continue;
        }
        if file_type.map(|t| t.is_dir()).unwrap_or(false) {
            if matches!(
                name.as_str(),
                "node_modules" | "target" | "__pycache__" | ".git" | "dist" | "build"
            ) {
                continue;
            }
        }

        nodes.push(FileNode {
            name,
            path: entry.path().to_string_lossy().to_string(),
            is_dir: file_type.map(|t| t.is_dir()).unwrap_or(false),
        });
    }

    nodes.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(nodes)
}

#[tauri::command]
pub async fn read_file(path: String) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|e| format!("读取文件失败: {e}"))
}

/// 删除文件或目录。
#[tauri::command]
pub async fn delete_file(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    if p.is_dir() {
        std::fs::remove_dir_all(p).map_err(|e| format!("删除目录失败: {e}"))
    } else {
        std::fs::remove_file(p).map_err(|e| format!("删除文件失败: {e}"))
    }
}

/// 重命名/移动文件。
#[tauri::command]
pub async fn rename_file(old_path: String, new_path: String) -> Result<(), String> {
    std::fs::rename(&old_path, &new_path).map_err(|e| format!("重命名失败: {e}"))
}

#[tauri::command]
pub async fn write_file(path: String, content: String) -> Result<(), String> {
    if let Some(parent) = Path::new(&path).parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    std::fs::write(&path, content).map_err(|e| format!("写入文件失败: {e}"))
}

// ---------------------------------------------------------------------------
// AI 聊天命令
// ---------------------------------------------------------------------------

/// 加载配置 + 注册 provider + 构建 provider handle 和工具注册表。
///
/// 抽取自 ensure_initialized / run_solo_planning / task_create /
/// subagent_run / code_completion / code_review / figma_to_code /
/// spec_generate / dtcloud_create_module 等命令中重复的初始化逻辑。
/// 任何需要创建 Agent 的命令都应调用此函数而非内联重复。
async fn build_agent_components(
    mcp_manager: &Mutex<dtcloud_code_plugin::process::McpProcessManager>,
) -> Result<(Arc<dyn dtcloud_code_core::provider::Provider>, Arc<dtcloud_code_core::tool::Registry>), String>
{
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
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| format!("provider 初始化失败: {e}"))?;
    let provider: Arc<dyn dtcloud_code_core::provider::Provider> = Arc::from(provider);

    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins(None) {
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
                });
            }
        }
    }

    if mcp_servers.is_empty() {
        return;
    }

    let mut manager = mcp_manager.lock().await;
    for server in &mcp_servers {
        match manager.spawn(&server.name, &server.command, &server.args, &server.env).await {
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
async fn ensure_initialized(state: &State<'_, AppState>) -> Result<(), String> {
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
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| format!("provider 初始化失败: {e}"))?;
    let provider: Arc<dyn dtcloud_code_core::provider::Provider> = Arc::from(provider);

    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins(None) {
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
                msg.push_str("- 已有数据库：调用 setup_dtcloud_database(mode=\"config\", ...) 填写连接信息\n");
                msg.push_str("- 自动安装：调用 setup_dtcloud_database(mode=\"auto\")\n");
                msg.push_str("- 暂时跳过：调用 setup_dtcloud_database(mode=\"skip\")\n\n");
                msg.push_str("跳过模式不影响代码浏览，但模块安装/更新功能不可用。");
            } else if !db_status.service_running {
                msg.push_str("PostgreSQL 已安装但服务未运行，请启动服务后重试。");
            } else if !db_status.user_exists || !db_status.database_exists {
                msg.push_str(&format!("数据库用户 '{}' 或数据库 '{}' 不存在。\n", 
                    "dtcloud", "dtcloud_dev"));
                msg.push_str("请使用 setup_dtcloud_database(mode=\"auto\") 自动创建，");
                msg.push_str("或手动执行：\n");
                msg.push_str("  sudo -u postgres createuser --createdb dtcloud\n");
                msg.push_str("  sudo -u postgres psql -c \"ALTER USER dtcloud WITH PASSWORD 'dtcloud';\"\n");
                msg.push_str("  sudo -u postgres createdb -O dtcloud dtcloud_dev");
            }
            return Err(msg);
        }
    }

    *initialized = true;
    Ok(())
}

/// 获取模型配置（完整版：包含每个 provider 的 models 列表）。
#[tauri::command]
pub async fn get_model_config() -> Result<serde_json::Value, String> {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    let providers: Vec<serde_json::Value> = config.providers.iter().map(|p| {
        serde_json::json!({
            "name": p.name,
            "kind": p.kind,
            "apiKey": if p.api_key.is_empty() { String::new() } else { "****".to_string() },
            "baseUrl": p.base_url,
            "model": p.model,
            "models": p.models,
        })
    }).collect();
    Ok(serde_json::json!({
        "defaultModel": config.default_model,
        "activeModel": config.default_model,
        "providers": providers,
    }))
}

/// 将 provider 配置写入 config.toml。
fn write_config_toml(default_model: &str, providers: &[serde_json::Value]) -> Result<(), String> {
    let home = std::env::var("HOME").map_err(|_| "无法获取 HOME 环境变量")?;
    let config_dir = std::path::PathBuf::from(home).join(".dtcloud-code");
    std::fs::create_dir_all(&config_dir).map_err(|e| format!("创建目录失败: {e}"))?;
    let config_path = config_dir.join("config.toml");

    // 读取现有配置（保留 tools/permissions 等其他字段）
    let mut content = if config_path.exists() {
        std::fs::read_to_string(&config_path).unwrap_or_default()
    } else {
        String::new()
    };

    // 替换或追加 default_model
    if content.contains("default_model") {
        // 简单字符串替换：找到 default_model = "..." 并替换
        let mut new_content = String::with_capacity(content.len());
        let mut remaining = content.as_str();
        while let Some(idx) = remaining.find("default_model") {
            // 复制 default_model 之前的部分
            new_content.push_str(&remaining[..idx]);
            // 跳过 default_model
            let after_key = &remaining[idx + "default_model".len()..];
            // 跳过 = "..." 部分
            if let Some(eq_pos) = after_key.find('=') {
                let after_eq = &after_key[eq_pos + 1..];
                if let Some(quote_start) = after_eq.find('"') {
                    let after_quote = &after_eq[quote_start + 1..];
                    if let Some(quote_end) = after_quote.find('"') {
                        // 跳过到引号后
                        remaining = &after_quote[quote_end + 1..];
                        new_content.push_str(&format!("default_model = \"{default_model}\""));
                        continue;
                    }
                }
            }
            // 解析失败，直接保留原内容
            new_content.push_str("default_model");
            remaining = after_key;
        }
        new_content.push_str(remaining);
        content = new_content;
    } else {
        content.insert_str(0, &format!("default_model = \"{default_model}\"\n\n"));
    }

    // 替换 providers 块
    let providers_block = build_providers_toml(providers);
    if content.contains("[[providers]]") {
        // 找到 providers 块的边界：保留 providers 之后的其他 TOML 段（如 [tools], [permissions]）
        let before_providers = content.split("[[providers]]").next().unwrap_or("").trim_end();
        // 从第一个 [[providers]] 之后开始，找到不属于 provider 字段的内容
        let after_first = content.splitn(2, "[[providers]]").nth(1).unwrap_or("");
        // 跳过所有 provider 条目（以 name/kind/base_url/model/api_key/models 开头的行）
        let mut after_providers = String::new();
        let mut in_providers = true;
        for line in after_first.lines() {
            let trimmed = line.trim();
            if in_providers {
                // provider 字段行或空行或 [[providers]] 开头的行
                if trimmed.starts_with("[[providers]]")
                    || trimmed.starts_with("name")
                    || trimmed.starts_with("kind")
                    || trimmed.starts_with("base_url")
                    || trimmed.starts_with("model")
                    || trimmed.starts_with("api_key")
                    || trimmed.starts_with("models")
                    || trimmed.is_empty()
                {
                    continue;
                }
                // 遇到其他 TOML 段（如 [tools]），停止跳过
                in_providers = false;
                after_providers.push_str(line);
                after_providers.push('\n');
            } else {
                after_providers.push_str(line);
                after_providers.push('\n');
            }
        }
        let after_trimmed = after_providers.trim();
        if after_trimmed.is_empty() {
            content = format!("{before_providers}\n\n{providers_block}");
        } else {
            content = format!("{before_providers}\n\n{providers_block}\n{after_trimmed}");
        }
    } else {
        content.push_str(&format!("\n\n{providers_block}"));
    }

    std::fs::write(&config_path, content).map_err(|e| format!("写入配置失败: {e}"))?;
    Ok(())
}

fn build_providers_toml(providers: &[serde_json::Value]) -> String {
    let mut lines = Vec::new();
    for p in providers {
        let name = escape_toml_string(p["name"].as_str().unwrap_or(""));
        let kind = escape_toml_string(p["kind"].as_str().unwrap_or("openai"));
        let base_url = escape_toml_string(p["baseUrl"].as_str().unwrap_or(""));
        let model = escape_toml_string(p["model"].as_str().unwrap_or(""));
        let api_key = p["apiKey"].as_str().unwrap_or("");
        let api_key_escaped = if api_key.is_empty() || api_key == "****" {
            String::new()
        } else {
            format!("api_key  = \"{}\"", escape_toml_string(api_key))
        };
        let models = p["models"].as_array().map(|a| {
            a.iter().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>()
        }).unwrap_or_default();

        lines.push(String::from("[[providers]]"));
        lines.push(format!("name     = \"{name}\""));
        lines.push(format!("kind     = \"{kind}\""));
        lines.push(format!("base_url = \"{base_url}\""));
        if !model.is_empty() {
            lines.push(format!("model    = \"{model}\""));
        }
        if !api_key_escaped.is_empty() {
            lines.push(api_key_escaped);
        }
        if !models.is_empty() {
            let escaped: Vec<String> = models.iter().map(|m| format!("\"{}\"", escape_toml_string(m))).collect();
            lines.push(format!("models   = [{}]", escaped.join(", ")));
        }
        lines.push(String::new());
    }
    lines.join("\n")
}

/// 转义 TOML 字符串中的特殊字符
fn escape_toml_string(s: &str) -> String {
    s.replace('\\', "\\\\")
     .replace('"', "\\\"")
     .replace('\n', "\\n")
     .replace('\r', "\\r")
     .replace('\t', "\\t")
}

/// 保存模型配置（支持多个 provider）。
#[tauri::command]
pub async fn set_model_config(app: AppHandle, config: serde_json::Value) -> Result<(), String> {
    let mut providers = config["providers"].as_array().cloned().unwrap_or_default();
    // 缺省 defaultModel 时回退到第一个 provider 名（而非硬编码 "deepseek"）
    let default_model = config["defaultModel"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| providers.first().and_then(|p| p["name"].as_str().map(String::from)))
        .unwrap_or_default();

    // 保留未在 UI 中重新输入的 API key：get_model_config 会把 key 掩码成 "****"，
    // 用户若未重新输入，前端会回传 "****"（或空串）。若直接写回会导致真实 key 永久
    // 丢失（build_providers_toml 会跳过空/"****" 的 key）。这里从磁盘现有配置读回
    // 真实 key 填补，确保往返不丢数据。
    let existing = dtcloud_code_config::loader::load_or_auto(None);
    let existing_keys: std::collections::HashMap<String, String> = existing
        .providers
        .iter()
        .map(|p| (p.name.clone(), p.api_key.clone()))
        .collect();
    for p in providers.iter_mut() {
        let masked = p["apiKey"]
            .as_str()
            .map(|s| s.is_empty() || s == "****")
            .unwrap_or(true);
        if masked {
            if let Some(name) = p["name"].as_str() {
                if let Some(real_key) = existing_keys.get(name) {
                    if !real_key.is_empty() {
                        p["apiKey"] = serde_json::Value::from(real_key.clone());
                    }
                }
            }
        }
    }

    // 写入 config.toml
    write_config_toml(&default_model, &providers)?;

    // 同时设置环境变量供当前进程使用
    std::env::set_var("DTCLOUD_DEFAULT_MODEL", &default_model);
    for p in &providers {
        if let (Some(name), Some(api_key)) = (p["name"].as_str(), p["apiKey"].as_str()) {
            if !api_key.is_empty() && api_key != "****" {
                let env_key = format!("{}_API_KEY", name.to_uppercase().replace('-', "_"));
                std::env::set_var(&env_key, api_key);
            }
        }
    }
    let _ = app.emit("model-changed", ());
    Ok(())
}

/// 切换当前使用的模型（持久化到 config.toml）。
#[tauri::command]
pub async fn switch_model(app: AppHandle, model_name: String) -> Result<String, String> {
    let mut config = dtcloud_code_config::loader::load_or_auto(None);

    // 支持 "provider/model" 格式（如 "deepseek/deepseek-coder"）
    let (provider_name, model_id) = if let Some((p, m)) = model_name.split_once('/') {
        (p.to_string(), Some(m.to_string()))
    } else {
        // 纯名称：先按 provider 名匹配，再按 model 名匹配
        let found_provider = config.providers.iter().find(|p| {
            p.name.to_lowercase() == model_name.to_lowercase()
        });
        if let Some(p) = found_provider {
            (p.name.clone(), None)
        } else {
            // 尝试在所有 provider 的 models 中查找
            let mut found = None;
            for p in &config.providers {
                if p.models.iter().any(|m| m.to_lowercase() == model_name.to_lowercase()) {
                    found = Some((p.name.clone(), Some(model_name.clone())));
                    break;
                }
                if p.model.to_lowercase() == model_name.to_lowercase() {
                    found = Some((p.name.clone(), Some(model_name.clone())));
                    break;
                }
            }
            match found {
                Some((name, model)) => (name, model),
                None => {
                    let available: Vec<String> = config.providers.iter().flat_map(|p| {
                        let mut names = vec![p.name.clone()];
                        if !p.model.is_empty() { names.push(p.model.clone()); }
                        names.extend(p.models.iter().cloned());
                        names
                    }).collect();
                    return Err(format!("未找到模型 '{model_name}'. 可用: {}", available.join(", ")));
                }
            }
        }
    };

    // 如果指定了具体 model，更新 provider 的 model 字段
    if let Some(model_id) = &model_id {
        if let Some(provider) = config.providers.iter_mut().find(|p| p.name == provider_name) {
            provider.model = model_id.clone();
        }
    }

    // 更新 default_model 为 provider 名称
    config.default_model = provider_name.clone();

    // 持久化
    let providers_json: Vec<serde_json::Value> = config.providers.iter().map(|p| {
        serde_json::json!({
            "name": p.name,
            "kind": p.kind,
            "baseUrl": p.base_url,
            "apiKey": p.api_key,
            "model": p.model,
            "models": p.models,
        })
    }).collect();
    write_config_toml(&config.default_model, &providers_json)?;
    let _ = app.emit("model-changed", ());

    let display_model = model_id.unwrap_or_else(|| config.providers.iter().find(|p| p.name == provider_name).map(|p| p.model.clone()).unwrap_or_default());
    Ok(format!("已切换到: {provider_name}/{display_model}"))
}

/// 发送消息给 AI。
#[tauri::command]
pub async fn chat_send(
    app: AppHandle,
    state: State<'_, AppState>,
    message: String,
) -> Result<(), String> {
    // 按字符(非字节)截断日志预览，避免中文消息在多字节字符中间切断 panic。
    let preview: String = message.chars().take(50).collect();
    eprintln!("[chat_send] 收到消息: {preview}");

    // ── 斜杠命令拦截 ──
    let trimmed = message.trim();
    if trimmed == "/mode" || trimmed.starts_with("/mode ") {
        let args = trimmed.strip_prefix("/mode").unwrap_or("").trim();
        // 桌面端本地化：将沙箱/审批轴的英文标签转为中文
        let sandbox_zh = |s: dtcloud_code_permission::SandboxMode| -> &'static str {
            match s {
                dtcloud_code_permission::SandboxMode::ReadOnly => "只读",
                dtcloud_code_permission::SandboxMode::WorkspaceWrite => "工作区写入",
                dtcloud_code_permission::SandboxMode::DangerFullAccess => "完全访问",
            }
        };
        let approval_zh = |p: dtcloud_code_permission::ApprovalPolicy| -> &'static str {
            match p {
                dtcloud_code_permission::ApprovalPolicy::Untrusted => "全部询问",
                dtcloud_code_permission::ApprovalPolicy::OnRequest => "自动编辑",
                dtcloud_code_permission::ApprovalPolicy::Never => "从不询问",
            }
        };

        // 本地化帮助文本
        let help = {
            let mut s = String::from("**可用模式**\n\n");
            for p in dtcloud_code_permission::ModePreset::all() {
                s.push_str(&format!(
                    "- `/mode {}` → **{}** + {} — {}\n",
                    p.name,
                    sandbox_zh(p.sandbox),
                    approval_zh(p.approval),
                    p.desc
                ));
            }
            s.push_str("\n💡 切换方式: `/mode <名称>`   例如: `/mode plan`");
            s
        };

        let text = if args.is_empty() {
            help
        } else {
            match dtcloud_code_permission::parse_mode_command(args) {
                Ok(Some(preset)) => format!(
                    "✅ 模式已切换 → **{}** ({}) + ({}) — {}",
                    preset.name,
                    sandbox_zh(preset.sandbox),
                    approval_zh(preset.approval),
                    preset.desc
                ),
                Ok(None) => help,
                Err(msg) => msg,
            }
        };
        let _ = app.emit("chat-event", ToolEvent { event_type: "text".into(), data: text });
        let _ = app.emit("chat-event", ToolEvent { event_type: "done".into(), data: String::new() });
        return Ok(());
    }
    if trimmed == "/model" || trimmed.starts_with("/model ") {
        let config = dtcloud_code_config::loader::load_or_auto(None);
        let args = trimmed.strip_prefix("/model").unwrap_or("").trim();
        if args.is_empty() {
            // 显示当前模型和可用列表
            let mut text = format!("**当前模型**: `{}`\n\n", config.default_model);
            if config.providers.is_empty() {
                text.push_str("⚠️ 未配置任何模型提供商。请在设置面板中配置 API Key。");
            } else {
                text.push_str("**可用模型**:\n");
                for p in &config.providers {
                    let marker = if p.name == config.default_model { " ✓" } else { "" };
                    text.push_str(&format!("- `{}` ({}){}\n", p.name, p.kind, marker));
                }
                text.push_str("\n使用 `/model <名称>` 切换模型。");
            }
            let _ = app.emit("chat-event", ToolEvent { event_type: "text".into(), data: text });
        } else {
            // 切换模型
            let found = config.providers.iter().find(|p| {
                p.name.to_lowercase().contains(&args.to_lowercase())
            });
            match found {
                Some(p) => {
                    // 更新环境变量
                    std::env::set_var("DTCLOUD_DEFAULT_MODEL", &p.name);
                    let text = format!("✅ 已切换到模型: **{}** ({})", p.name, p.kind);
                    let _ = app.emit("chat-event", ToolEvent { event_type: "text".into(), data: text });
                }
                None => {
                    let available: Vec<String> = config.providers.iter().map(|p| p.name.clone()).collect();
                    let text = format!("❌ 未找到模型 `{}`。可用模型: {}", args, available.join(", "));
                    let _ = app.emit("chat-event", ToolEvent { event_type: "text".into(), data: text });
                }
            }
        }
        let _ = app.emit("chat-event", ToolEvent { event_type: "done".into(), data: String::new() });
        return Ok(());
    }
    if trimmed == "/compact" {
        let text = "上下文压缩在桌面模式下自动管理，无需手动执行。".to_string();
        let _ = app.emit("chat-event", ToolEvent { event_type: "text".into(), data: text });
        let _ = app.emit("chat-event", ToolEvent { event_type: "done".into(), data: String::new() });
        return Ok(());
    }
    if trimmed == "/bg" || trimmed.starts_with("/bg ") {
        let text = "后台任务功能暂未在桌面端实现，请使用终端版 (`/bg <prompt>`) 执行。".to_string();
        let _ = app.emit("chat-event", ToolEvent { event_type: "text".into(), data: text });
        let _ = app.emit("chat-event", ToolEvent { event_type: "done".into(), data: String::new() });
        return Ok(());
    }
    if trimmed == "/distill" || trimmed.starts_with("/distill ") {
        let text = "技能提炼功能暂未在桌面端实现，请使用终端版 (`/distill`) 执行。".to_string();
        let _ = app.emit("chat-event", ToolEvent { event_type: "text".into(), data: text });
        let _ = app.emit("chat-event", ToolEvent { event_type: "done".into(), data: String::new() });
        return Ok(());
    }

    ensure_initialized(&state).await?;

    // 取出组件（不持锁运行 agent）
    let provider = state
        .provider
        .lock()
        .await
        .clone()
        .ok_or("provider 未初始化")?;
    let registry = state
        .registry
        .lock()
        .await
        .clone()
        .ok_or("registry 未初始化")?;
    let session_id = state.session_id.lock().await.clone();

    eprintln!("[chat_send] provider/model = {}", provider.model());

    // 创建流式事件 channel
    let (tx, mut rx) =
        tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();

    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        "你是 DTCloud 编程智能体，一个企业级 AI 编码助手。\
         使用可用工具来读写、编辑、搜索文件以及运行命令，完成用户的任务。\
         请始终使用中文回复，除非用户明确要求使用英文。\
         使用表情符号让回复更清晰（🎯 目标，✅ 完成，📝 备注，⚠️ 警告，💡 提示，🔧 修复，🚀 特性，📖 文档）。\
         使用 Markdown 标题（## / ###）组织内容结构。\
         当需要编辑文件时，优先使用 edit_file 进行精确修改，使用 write_file 创建新文件或完全重写。",
    );
    // Inject DTCloud environment context (framework path, addons_ai dir,
    // module reuse index). Non-DTCloud environments: no-op.
    if let Some(ctx) = dtcloud_code_core::dtcloud::build_dtcloud_context() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }

    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: 0,
        system_prompt,
        session_id,
        max_subagent_depth: 1,
        context_window: 0,
        auto_mode: false,
    };

    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider, registry, agent_config)
            .with_chunk_sender(tx);

    // 设置沙箱
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| ".".into());
    let sandbox = dtcloud_code_permission::Sandbox::from_config(&cwd, &[], &[], &[]);
    agent = agent.with_sandbox(Some(Arc::new(sandbox)));

    // 启动事件转发（并行于 agent.run）
    let app_fwd = app.clone();
    let forwarder = tokio::spawn(async move {
        use dtcloud_code_core::agent::StreamEvent;
        while let Some(event) = rx.recv().await {
            let (event_type, data) = match &event {
                StreamEvent::TextDelta(t) => ("text", t.clone()),
                StreamEvent::ReasoningDelta(t) => ("reasoning", t.clone()),
                StreamEvent::ToolCall { name, .. } => ("tool_call", name.clone()),
                StreamEvent::ToolResult { name, success, result, .. } => {
                    let s = if *success {
                        // 按字符(非字节)截断到 80 个字符，避免在多字节 UTF-8
                        // 字符中间切断导致 panic（中文/emoji 工具结果）。
                        let r: String = result.chars().take(80).collect();
                        format!("{name} — {r}")
                    } else {
                        format!("{name} 失败")
                    };
                    ("tool_result", s)
                }
                StreamEvent::Done => ("done", String::new()),
                StreamEvent::Error(e) => ("error", e.clone()),
            };
            let _ = app_fwd.emit(
                "chat-event",
                ToolEvent {
                    event_type: event_type.into(),
                    data,
                },
            );
        }
    });

    // 运行 agent
    eprintln!("[chat_send] 开始运行 agent...");
    let result = agent.run(&message).await;
    eprintln!("[chat_send] agent 运行结束: {:?}", result.is_ok());

    // 等转发结束
    let _ = forwarder.await;

    match result {
        Ok(()) => Ok(()),
        Err(dtcloud_code_core::error::CoreError::Cancelled) => Ok(()),
        Err(e) => {
            let _ = app.emit(
                "chat-event",
                ToolEvent {
                    event_type: "error".into(),
                    data: format!("{e}"),
                },
            );
            Ok(())
        }
    }
}

/// 取消当前 AI 对话（占位——agent 每次重建，无法跨调用取消）。
#[tauri::command]
pub async fn chat_cancel() -> Result<(), String> {
    Ok(())
}

/// 获取聊天历史（占位）。
#[tauri::command]
pub async fn chat_history() -> Result<Vec<ChatMessage>, String> {
    Ok(Vec::new())
}

// ---------------------------------------------------------------------------
// 集成终端命令
// ---------------------------------------------------------------------------

/// 终端 writer 存储。
static TERMINAL_WRITERS: once_cell::sync::Lazy<
    tokio::sync::RwLock<
        std::collections::HashMap<u32, std::sync::Arc<tokio::sync::Mutex<Option<tokio::process::ChildStdin>>>>,
    >,
> = once_cell::sync::Lazy::new(|| tokio::sync::RwLock::new(std::collections::HashMap::new()));

static TERMINAL_COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 启动终端会话。
#[tauri::command]
pub async fn terminal_create(
    app: AppHandle,
    cwd: Option<String>,
) -> Result<u32, String> {
    use tokio::io::AsyncReadExt;

    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());

    let mut cmd = tokio::process::Command::new(&shell);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .arg("-i");

    if let Some(dir) = &cwd {
        cmd.current_dir(dir);
    }

    let mut child = cmd.spawn().map_err(|e| format!("启动 shell 失败: {e}"))?;

    let stdin = child.stdin.take().ok_or("无法获取 stdin")?;
    let stdout = child.stdout.take().ok_or("无法获取 stdout")?;
    let stderr = child.stderr.take();

    let id = TERMINAL_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let stdin_arc = std::sync::Arc::new(tokio::sync::Mutex::new(Some(stdin)));

    TERMINAL_WRITERS
        .write()
        .await
        .insert(id, stdin_arc.clone());

    // 后台读取 stdout 并发到前端
    let app_clone = app.clone();
    let id_clone = id;
    tokio::spawn(async move {
        let mut reader = stdout;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let data = String::from_utf8_lossy(&buf[..n]).to_string();
                    let _ = app_clone.emit(
                        "terminal-output",
                        serde_json::json!({ "id": id_clone, "data": data }),
                    );
                }
                Err(_) => break,
            }
        }
    });

    // 后台读取 stderr
    if let Some(mut stderr) = stderr {
        let app_clone2 = app.clone();
        let id_clone2 = id;
        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        let data = String::from_utf8_lossy(&buf[..n]).to_string();
                        let _ = app_clone2.emit(
                            "terminal-output",
                            serde_json::json!({ "id": id_clone2, "data": data }),
                        );
                    }
                    Err(_) => break,
                }
            }
        });
    }

    Ok(id)
}

/// 向终端写入数据。
#[tauri::command]
pub async fn terminal_write(id: u32, data: String) -> Result<(), String> {
    let writers = TERMINAL_WRITERS.read().await;
    if let Some(stdin_arc) = writers.get(&id) {
        let mut guard = stdin_arc.lock().await;
        if let Some(stdin) = guard.as_mut() {
            use tokio::io::AsyncWriteExt;
            stdin.write_all(data.as_bytes())
                .await
                .map_err(|e| format!("写入终端失败: {e}"))?;
            stdin.flush().await.ok();
        }
    }
    Ok(())
}

/// 调整终端大小（占位——tokio::process 不支持 PTY resize）。
#[tauri::command]
pub async fn terminal_resize(_id: u32, _cols: u16, _rows: u16) -> Result<(), String> {
    Ok(())
}

/// 关闭终端。
#[tauri::command]
pub async fn terminal_kill(id: u32) -> Result<(), String> {
    TERMINAL_WRITERS.write().await.remove(&id);
    Ok(())
}

// ---------------------------------------------------------------------------
// Git 命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
pub struct GitCommit {
    pub hash: String,
    pub message: String,
    pub author: String,
    pub date: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct GitFile {
    pub path: String,
    pub status: String,
    pub additions: usize,
    pub deletions: usize,
}

/// 获取 Git 信息（当前分支 + 最近提交）。
#[tauri::command]
pub async fn git_info() -> Result<serde_json::Value, String> {
    let branch = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            } else {
                None
            }
        })
        .unwrap_or_default();

    let log = std::process::Command::new("git")
        .args(["log", "--oneline", "--format=%H|%s|%an|%cr", "-20"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).to_string())
            } else {
                None
            }
        })
        .unwrap_or_default();

    let commits: Vec<GitCommit> = log
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.splitn(4, '|').collect();
            if parts.len() == 4 {
                Some(GitCommit {
                    hash: parts[0].to_string(),
                    message: parts[1].to_string(),
                    author: parts[2].to_string(),
                    date: parts[3].to_string(),
                })
            } else {
                None
            }
        })
        .collect();

    Ok(serde_json::json!({ "branch": branch, "commits": commits }))
}

/// 获取 Git 变更状态。
#[tauri::command]
pub async fn git_status() -> Result<serde_json::Value, String> {
    let output = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .output()
        .map_err(|e| format!("git status 失败: {e}"))?;

    if !output.status.success() {
        return Ok(serde_json::json!({ "files": [], "current_diff": "" }));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let files: Vec<GitFile> = stdout
        .lines()
        .filter_map(|line| {
            if line.len() < 3 {
                return None;
            }
            let status = line[..2].trim().to_string();
            let path = line[3..].trim().to_string();
            Some(GitFile {
                path,
                status: status.chars().next().unwrap_or('M').to_string(),
                additions: 0,
                deletions: 0,
            })
        })
        .collect();

    let diff = std::process::Command::new("git")
        .args(["diff"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).to_string())
            } else {
                None
            }
        })
        .unwrap_or_default();

    Ok(serde_json::json!({ "files": files, "current_diff": diff }))
}

/// 获取指定文件的 diff。
#[tauri::command]
pub async fn git_diff(path: String) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .args(["diff", "--", &path])
        .output()
        .map_err(|e| format!("git diff 失败: {e}"))?;

    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).to_string());
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Git 提交。
#[tauri::command]
pub async fn git_commit(message: String) -> Result<(), String> {
    // 先 stage all
    let add = std::process::Command::new("git")
        .args(["add", "-A"])
        .status()
        .map_err(|e| format!("git add 失败: {e}"))?;

    if !add.success() {
        return Err("git add 失败".into());
    }

    let commit = std::process::Command::new("git")
        .args(["commit", "-m", &message])
        .status()
        .map_err(|e| format!("git commit 失败: {e}"))?;

    if !commit.success() {
        return Err("git commit 失败（可能没有变更）".into());
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// SOLO 模式命令
// ---------------------------------------------------------------------------

use tokio_util::sync::CancellationToken;

/// SOLO 任务状态。
pub struct SoloState {
    pub cancel_token: Mutex<Option<CancellationToken>>,
    pub confirmed: Mutex<bool>,
}

impl Default for SoloState {
    fn default() -> Self {
        Self {
            cancel_token: Mutex::new(None),
            confirmed: Mutex::new(false),
        }
    }
}

/// 启动 SOLO 任务（规划阶段）。
///
/// AI 分析需求 → 生成计划 → 发送 plan 事件 → 等待用户确认。
#[tauri::command]
pub async fn solo_start(
    app: AppHandle,
    state: State<'_, SoloState>,
    prompt: String,
) -> Result<(), String> {
    let token = CancellationToken::new();
    *state.cancel_token.lock().await = Some(token.clone());
    *state.confirmed.lock().await = false;

    let app_clone = app.clone();
    let token_clone = token.clone();

    tokio::spawn(async move {
        if let Err(e) = run_solo_planning(app_clone.clone(), &prompt, token_clone).await {
            let _ = app_clone.emit(
                "solo-event",
                serde_json::json!({ "event_type": "error", "data": format!("{e}") }),
            );
        }
    });

    Ok(())
}

/// SOLO 规划阶段：用 AI 生成计划。
async fn run_solo_planning(
    app: AppHandle,
    prompt: &str,
    _cancel: CancellationToken,
) -> Result<(), String> {
    use dtcloud_code_core::agent::StreamEvent;

    let state = app.state::<AppState>();
    let (provider, registry) = build_agent_components(&state.mcp_manager).await?;

    // SOLO 系统提示
    let solo_prompt = format!(
        "You are DTCloud 编程智能体 in SOLO mode. \
         The user wants: {prompt}\n\n\
         Analyze the request and create a detailed execution plan. \
         Output the plan in Markdown format with:\n\
         ## 需求分析\n\
         Brief analysis of what needs to be done.\n\n\
         ## 执行步骤\n\
         A numbered list of concrete steps to complete the task.\n\n\
         ## 涉及文件\n\
         List of files that will be created or modified.\n\n\
         ## 技术方案\n\
         Key technical decisions.\n\n\
         Use the available tools to explore the project structure first, \
         then generate the plan. Respond in Chinese."
    );

    let session_id = dtcloud_code_core::session_store::new_session_id();
    let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(&solo_prompt);

    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: 10,
        system_prompt,
        session_id,
        max_subagent_depth: 1,
        context_window: 0,
        auto_mode: false,
    };

    // 创建事件 channel
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();

    let mut agent = dtcloud_code_core::agent::Agent::new(provider, registry, agent_config)
        .with_chunk_sender(tx);

    // 设置只读沙箱（规划阶段）
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| ".".into());
    let sandbox = dtcloud_code_permission::Sandbox::from_config(&cwd, &[], &[], &[]);
    agent = agent.with_sandbox(Some(Arc::new(sandbox)));

    // 转发事件到前端
    let app_fwd = app.clone();
    let forwarder = tokio::spawn(async move {
        let mut full_text = String::new();
        while let Some(event) = rx.recv().await {
            match event {
                StreamEvent::TextDelta(t) => {
                    full_text.push_str(&t);
                    let _ = app_fwd.emit(
                        "solo-event",
                        serde_json::json!({ "event_type": "text", "data": t }),
                    );
                }
                StreamEvent::Done => {
                    // 发送完整计划
                    let _ = app_fwd.emit(
                        "solo-event",
                        serde_json::json!({ "event_type": "plan", "data": full_text }),
                    );
                }
                StreamEvent::Error(e) => {
                    let _ = app_fwd.emit(
                        "solo-event",
                        serde_json::json!({ "event_type": "error", "data": e }),
                    );
                }
                _ => {}
            }
        }
    });

    let _ = agent.run("请分析需求并生成计划").await;
    let _ = forwarder.await;

    Ok(())
}

/// 确认 SOLO 计划，开始执行。
#[tauri::command]
pub async fn solo_confirm(
    app: AppHandle,
    state: State<'_, SoloState>,
) -> Result<(), String> {
    *state.confirmed.lock().await = true;

    let token = state
        .cancel_token
        .lock()
        .await
        .clone()
        .ok_or("没有活跃的 SOLO 任务")?;

    let app_clone = app.clone();
    let token_clone = token.clone();

    tokio::spawn(async move {
        if let Err(e) = run_solo_execution(app_clone.clone(), token_clone).await {
            let _ = app_clone.emit(
                "solo-event",
                serde_json::json!({ "event_type": "error", "data": format!("{e}") }),
            );
        }
    });

    Ok(())
}

/// SOLO 执行阶段（占位——后续接入完整 agent）。
async fn run_solo_execution(app: AppHandle, _cancel: CancellationToken) -> Result<(), String> {
    // 发送执行进度
    for i in 1..=3 {
        let _ = app.emit(
            "solo-event",
            serde_json::json!({
                "event_type": "step_start",
                "step_id": i,
                "data": format!("步骤 {i}")
            }),
        );

        tokio::time::sleep(std::time::Duration::from_secs(1)).await;

        let _ = app.emit(
            "solo-event",
            serde_json::json!({
                "event_type": "step_done",
                "step_id": i,
                "data": "完成"
            }),
        );
    }

    let _ = app.emit(
        "solo-event",
        serde_json::json!({
            "event_type": "done",
            "data": "SOLO 执行完成"
        }),
    );

    Ok(())
}

/// 取消 SOLO 任务。
#[tauri::command]
pub async fn solo_cancel(state: State<'_, SoloState>) -> Result<(), String> {
    if let Some(token) = state.cancel_token.lock().await.take() {
        token.cancel();
    }
    Ok(())
}

/// 获取当前工作目录（用于 # 上下文引用）。
#[tauri::command]
pub async fn get_project_path() -> Result<String, String> {
    std::env::current_dir()
        .map(|p| p.display().to_string())
        .map_err(|e| format!("无法获取工作目录: {e}"))
}

/// 检查 DTCloud 环境状态（PostgreSQL + 框架 + venv）。
#[tauri::command]
pub async fn check_dtcloud_environment() -> Result<serde_json::Value, String> {
    let dtcloud_installed = dtcloud_code_core::dtcloud::detect_dtcloud();
    let db_status = dtcloud_code_core::dtcloud::detect_database();
    let venv_ok = dtcloud_code_core::dtcloud::dtcloud_base_path()
        .join(".venv").join("bin").join("python").exists();

    Ok(serde_json::json!({
        "dtcloud_installed": dtcloud_installed,
        "db_available": db_status.psql_available,
        "db_running": db_status.service_running,
        "db_user_exists": db_status.user_exists,
        "db_exists": db_status.database_exists,
        "db_ready": db_status.is_ready(),
        "venv_ok": venv_ok,
    }))
}

/// 配置 DTCloud 数据库连接。
/// 支持三种模式：
///   - config: 用户提供已有的数据库连接信息
///   - auto: 自动安装 PostgreSQL
///   - skip: 跳过数据库设置（仅限只读操作）
#[tauri::command]
pub async fn setup_dtcloud_database(
    mode: String,
    db_host: Option<String>,
    db_port: Option<String>,
    db_user: Option<String>,
    db_password: Option<String>,
    db_name: Option<String>,
) -> Result<String, String> {
    match mode.as_str() {
        "config" => {
            // 用户提供已有数据库信息 → 写入 dtcloud.conf
            let conf_path = dtcloud_code_core::dtcloud::dtcloud_base_path().join("dtcloud.conf");
            let existing = std::fs::read_to_string(&conf_path).unwrap_or_default();
            let mut lines: Vec<String> = existing.lines().map(|l| l.to_string()).collect();

            // 更新或追加配置
            let updates = [
                ("db_host", db_host.as_deref().unwrap_or("127.0.0.1")),
                ("db_port", db_port.as_deref().unwrap_or("5432")),
                ("db_user", db_user.as_deref().unwrap_or("dtcloud")),
                ("db_password", db_password.as_deref().unwrap_or("dtcloud")),
                ("db_name", db_name.as_deref().unwrap_or("dtcloud_dev")),
            ];
            for (key, val) in &updates {
                let found = lines.iter_mut().find(|l| l.trim().starts_with(key));
                if let Some(line) = found {
                    *line = format!("{} = {}", key, val);
                } else {
                    lines.push(format!("{} = {}", key, val));
                }
            }
            std::fs::write(&conf_path, lines.join("\n"))
                .map_err(|e| format!("写入数据库配置失败: {e}"))?;
            Ok("✅ 数据库连接信息已保存".into())
        }
        "auto" => {
            // 自动安装 PostgreSQL + 创建用户和数据库
            if dtcloud_code_core::dtcloud::try_install_postgresql() {
                let _ = dtcloud_code_core::dtcloud::create_database_user();
                Ok("✅ PostgreSQL 已安装并配置完成".into())
            } else {
                Err("❌ 自动安装 PostgreSQL 失败，请手动安装后重试".into())
            }
        }
        "skip" => {
            Ok("⏸ 已跳过数据库设置。部分功能（模块安装/更新）不可用，只读操作不受影响。".into())
        }
        _ => Err(format!("未知模式: {mode}，支持: config / auto / skip")),
    }
}

/// 配置 DTCloud 框架路径。
/// 支持三种模式：
///   - config: 用户指定已有的框架路径
///   - auto: 自动克隆 DTCloud 框架
///   - skip: 跳过框架设置（仅限普通代码编辑）
#[tauri::command]
pub async fn setup_dtcloud_framework(
    mode: String,
    path: Option<String>,
) -> Result<String, String> {
    match mode.as_str() {
        "config" => {
            let framework_path = path.ok_or("请提供框架路径")?;
            let p = std::path::Path::new(&framework_path);
            if !p.join("odoo-bin").exists() && !p.join("__manifest__.py").exists() {
                return Err("指定路径下未找到 DTCloud 框架（缺少 odoo-bin 或 __manifest__.py）".into());
            }
            // 写入 dtcloud.conf 或创建 symlink 指向框架路径
            std::fs::write(
                dtcloud_code_core::dtcloud::dtcloud_code_dir().join("framework_path"),
                &framework_path,
            ).map_err(|e| format!("写入框架路径失败: {e}"))?;
            Ok(format!("✅ DTCloud 框架路径已配置: {framework_path}"))
        }
        "auto" => {
            dtcloud_code_core::dtcloud::clone_dtcloud()?;
            dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir();
            Ok("✅ DTCloud 框架已自动安装完成".into())
        }
        "skip" => {
            Ok("⏸ 已跳过 DTCloud 框架设置。仅支持普通代码编辑，DTCloud 模块开发功能不可用。".into())
        }
        _ => Err(format!("未知模式: {mode}，支持: config / auto / skip")),
    }
}

// ---------------------------------------------------------------------------
// 文件搜索命令
// ---------------------------------------------------------------------------

/// 搜索项目文件（用于 # 上下文引用）。
///
/// 递归扫描目录，返回匹配的文件（排除 .git/node_modules/target 等）。
#[tauri::command]
pub async fn search_files(
    root_path: String,
    query: String,
) -> Result<Vec<FileNode>, String> {

    let root = Path::new(&root_path);
    if !root.is_dir() {
        return Err(format!("不是目录: {root_path}"));
    }

    let max_results = 100;
    let mut results: Vec<FileNode> = Vec::new();
    let mut queue: VecDeque<std::path::PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());

    let query_lower = query.to_lowercase();

    while let Some(dir) = queue.pop_front() {
        if results.len() >= max_results {
            break;
        }

        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };

        for entry in entries.flatten() {
            if results.len() >= max_results {
                break;
            }

            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();

            // 跳过隐藏和忽略目录
            if name.starts_with('.') {
                continue;
            }

            let file_type = entry.file_type().ok();
            let is_dir = file_type.map(|t| t.is_dir()).unwrap_or(false);

            if is_dir {
                if matches!(
                    name.as_str(),
                    "node_modules" | "target" | "__pycache__" | ".git" | "dist" | "build" | ".venv" | "venv"
                ) {
                    continue;
                }
                queue.push_back(path);
            } else {
                // 过滤：query 为空时返回所有，否则按名称/路径匹配
                let matches = query_lower.is_empty()
                    || name.to_lowercase().contains(&query_lower)
                    || path.to_string_lossy().to_lowercase().contains(&query_lower);

                if matches {
                    results.push(FileNode {
                        name,
                        path: path.to_string_lossy().to_string(),
                        is_dir: false,
                    });
                }
            }
        }
    }

    // 按名称排序
    results.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    Ok(results)
}

// ---------------------------------------------------------------------------
// 代码补全命令（CUE）
// ---------------------------------------------------------------------------

/// 请求代码补全。
///
/// 接收当前文件路径、光标前后的文本，返回 LLM 生成的补全建议。
#[tauri::command]
pub async fn code_completion(
    file_path: String,
    prefix: String,
    suffix: String,
    language: String,
) -> Result<String, String> {
    // 加载配置
    let config = dtcloud_code_config::loader::load_or_auto(None);
    if config.providers.is_empty() {
        return Err("未配置 API key".into());
    }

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
    };

    // 直接用 reqwest 调用 OpenAI 兼容 API（轻量，不走完整 agent）
    let api_key = if !provider_cfg.api_key.is_empty() {
        provider_cfg.api_key.clone()
    } else if !provider_cfg.api_key_env.is_empty() {
        std::env::var(&provider_cfg.api_key_env).unwrap_or_default()
    } else {
        String::new()
    };
    if api_key.is_empty() {
        return Err("API key 未配置".into());
    }

    let base_url = provider_cfg
        .base_url
        .trim_end_matches('/')
        .to_string();

    let model = provider_cfg.model.clone();

    // 构建补全 prompt
    let file_name = file_path
        .split('/')
        .next_back()
        .unwrap_or("unknown");

    let prompt = format!(
        "You are a code completion engine. Complete the code at the cursor position.\n\
         File: {file_name} ({language})\n\n\
         Code before cursor:\n```\n{prefix}\n```\n\n\
         Code after cursor:\n```\n{suffix}\n```\n\n\
         Rules:\n\
         - Output ONLY the code that should be inserted at the cursor position.\n\
         - Do NOT repeat code before the cursor.\n\
         - Do NOT use markdown fences.\n\
         - Keep it concise (max 10 lines).\n\
         - Match the surrounding style and indentation."
    );

    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": "You are a code completion engine. Output only the code to insert."},
            {"role": "user", "content": prompt}
        ],
        "max_tokens": 256,
        "temperature": 0.2,
        "stream": false,
    });

    let client = reqwest::Client::new();
    let url = format!("{base_url}/chat/completions");

    let resp = client
        .post(&url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("补全请求失败: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("API 错误 {status}: {text}"));
    }

    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析响应失败: {e}"))?;

    let completion = json
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    // 清理可能的 markdown fence
    let cleaned = completion
        .strip_prefix("```")
        .unwrap_or(&completion)
        .strip_suffix("```")
        .unwrap_or(completion.trim_end_matches("```"))
        .trim()
        .to_string();

    Ok(cleaned)
}

/// 智能代码审查：获取当前 diff，发送给 AI 审查。
#[tauri::command]
pub async fn code_review(app: AppHandle) -> Result<(), String> {
    // 获取 diff
    let diff_output = std::process::Command::new("git")
        .args(["diff"])
        .output()
        .map_err(|e| format!("git diff 失败: {e}"))?;

    let diff = if diff_output.status.success() {
        String::from_utf8_lossy(&diff_output.stdout).to_string()
    } else {
        String::new()
    };

    // 也获取 staged diff
    let staged_output = std::process::Command::new("git")
        .args(["diff", "--cached"])
        .output()
        .ok();

    let staged = if let Some(o) = staged_output {
        if o.status.success() {
            String::from_utf8_lossy(&o.stdout).to_string()
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let full_diff = if diff.is_empty() && staged.is_empty() {
        // 没有未提交的 diff，直接返回提示
        let _ = app.emit(
            "review-event",
            serde_json::json!({ "event_type": "result", "data": "没有检测到代码变更（git diff 为空）。请先修改代码后再审查。" }),
        );
        let _ = app.emit(
            "review-event",
            serde_json::json!({ "event_type": "done", "data": "" }),
        );
        return Ok(());
    } else if !diff.is_empty() && !staged.is_empty() {
        format!("## 未暂存变更\n\n```diff\n{diff}\n```\n\n## 已暂存变更\n\n```diff\n{staged}\n```")
    } else if !staged.is_empty() {
        format!("```diff\n{staged}\n```")
    } else {
        format!("```diff\n{diff}\n```")
    };

    // 发送审查请求
    let _ = app.emit(
        "review-event",
        serde_json::json!({ "event_type": "status", "data": "正在审查代码..." }),
    );

    // 加载配置
    let config = dtcloud_code_config::loader::load_or_auto(None);
    if config.providers.is_empty() {
        return Err("未配置 API key".into());
    }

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
    };

    let api_key = if !provider_cfg.api_key.is_empty() {
        provider_cfg.api_key.clone()
    } else if !provider_cfg.api_key_env.is_empty() {
        std::env::var(&provider_cfg.api_key_env).unwrap_or_default()
    } else {
        String::new()
    };
    if api_key.is_empty() {
        return Err("API key 未配置".into());
    }

    let base_url = provider_cfg.base_url.trim_end_matches('/').to_string();
    let model = provider_cfg.model.clone();

    let prompt = format!(
        "你是一位资深代码审查工程师。请审查以下代码变更，从以下维度给出评价：\n\n\
         ## 审查维度\n\
         1. **正确性** — 逻辑是否正确？有无 bug？\n\
         2. **安全性** — 有无安全漏洞？（注入、XSS、敏感信息泄露等）\n\
         3. **性能** — 有无性能问题？\n\
         4. **可读性** — 代码风格、命名是否清晰？\n\
         5. **最佳实践** — 是否遵循语言/框架的最佳实践？\n\n\
         ## 代码变更\n\
         {full_diff}\n\n\
         ## 输出格式\n\
         请用以下格式输出：\n\n\
         ### 总体评分\n\
         ⭐ X/5 — 一句话总结\n\n\
         ### 详细分析\n\
         逐维度分析，指出具体问题。\n\n\
         ### 问题列表\n\
         按严重程度排列（🔴 严重 / 🟡 警告 / 🟢 建议）\n\n\
         ### 改进建议\n\
         具体的改进方向。"
    );

    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": "你是一位资深代码审查工程师，擅长发现代码中的问题和风险。"},
            {"role": "user", "content": prompt}
        ],
        "max_tokens": 2000,
        "temperature": 0.3,
        "stream": false,
    });

    let client = reqwest::Client::new();
    let url = format!("{base_url}/chat/completions");

    let _ = app.emit(
        "review-event",
        serde_json::json!({ "event_type": "status", "data": "AI 正在分析代码..." }),
    );

    let resp = client
        .post(&url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("审查请求失败: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("API 错误 {status}: {text}"));
    }

    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析响应失败: {e}"))?;

    let review = json
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("审查结果为空")
        .to_string();

    let _ = app.emit(
        "review-event",
        serde_json::json!({ "event_type": "result", "data": review }),
    );
    let _ = app.emit(
        "review-event",
        serde_json::json!({ "event_type": "done", "data": "" }),
    );

    Ok(())
}

/// 根据需求描述生成结构化技术规格文档。
///
/// 结果通过 `spec-event` 事件（payload 为纯文本）回传给前端；
/// 命令返回即表示生成完成。
#[tauri::command]
pub async fn spec_generate(app: AppHandle, requirement: String) -> Result<(), String> {
    let requirement = requirement.trim();
    if requirement.is_empty() {
        return Err("需求描述不能为空".into());
    }

    let config = dtcloud_code_config::loader::load_or_auto(None);
    if config.providers.is_empty() {
        return Err("未配置 API key".into());
    }

    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or("没有可用的 provider")?;

    let api_key = if !provider_entry.api_key.is_empty() {
        provider_entry.api_key.clone()
    } else if !provider_entry.api_key_env.is_empty() {
        std::env::var(&provider_entry.api_key_env).unwrap_or_default()
    } else {
        String::new()
    };
    if api_key.is_empty() {
        return Err("API key 未配置".into());
    }

    let base_url = provider_entry.base_url.trim_end_matches('/').to_string();
    let model = provider_entry.model.clone();

    let system = "你是一位资深软件架构师与需求分析师。根据用户的需求描述，\
输出一份结构化、可执行的技术规格文档。使用 Markdown，依次包含以下章节：\
概述、功能需求、数据模型、接口设计、非功能需求、里程碑与任务拆解、验收标准。\
要求严谨、具体、可验证、无歧义。";
    let prompt = format!("# 需求描述\n\n{requirement}\n\n请生成完整的技术规格文档。");

    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": prompt},
        ],
        "max_tokens": 2500,
        "temperature": 0.3,
        "stream": false,
    });

    let client = reqwest::Client::new();
    let url = format!("{base_url}/chat/completions");

    let resp = client
        .post(&url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("生成请求失败: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("API 错误 {status}: {text}"));
    }

    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析响应失败: {e}"))?;

    let spec = json
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("生成结果为空")
        .to_string();

    let _ = app.emit("spec-event", spec);

    Ok(())
}

// ---------------------------------------------------------------------------
// 代码索引命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
pub struct SymbolInfo {
    pub name: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
}

/// 构建项目代码索引（提取所有符号）。
#[tauri::command]
pub async fn build_index(
    app: AppHandle,
    root_path: String,
) -> Result<(), String> {

    let root = Path::new(&root_path);
    if !root.is_dir() {
        return Err(format!("不是目录: {root_path}"));
    }

    let _ = app.emit(
        "index-event",
        serde_json::json!({ "event_type": "start", "data": "正在扫描项目文件..." }),
    );

    // 收集源代码文件
    let mut files: Vec<String> = Vec::new();
    let mut queue: VecDeque<std::path::PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());

    let code_exts = ["py", "rs", "js", "ts", "go", "java", "c", "cpp", "h"];

    while let Some(dir) = queue.pop_front() {
        if files.len() >= 500 {
            break;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') { continue; }
            let path = entry.path();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                if matches!(name.as_str(), "node_modules" | "target" | "__pycache__" | ".git" | "dist" | "build" | ".venv" | "venv") {
                    continue;
                }
                queue.push_back(path);
            } else {
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if code_exts.contains(&ext) {
                    files.push(path.to_string_lossy().to_string());
                }
            }
        }
    }

    let total = files.len();
    let _ = app.emit(
        "index-event",
        serde_json::json!({ "event_type": "progress", "data": format!("找到 {total} 个源代码文件，正在提取符号...") }),
    );

    // 用 codegraph 的 list_symbols 提取符号
    let mut all_symbols: Vec<SymbolInfo> = Vec::new();

    for (i, file_path) in files.iter().enumerate() {
        if i % 20 == 0 {
            let pct = (i * 100 / total.max(1)) as u32;
            let _ = app.emit(
                "index-event",
                serde_json::json!({ "event_type": "progress", "data": format!("索引中 {i}/{total} ({pct}%)") }),
            );
        }

        // 用正则简单提取符号（轻量，不依赖 codegraph tool 运行时）
        if let Ok(content) = std::fs::read_to_string(file_path) {
            let ext = Path::new(file_path).extension().and_then(|e| e.to_str()).unwrap_or("");
            let symbols = extract_symbols(&content, ext, file_path);
            all_symbols.extend(symbols);
        }
    }

    let symbol_count = all_symbols.len();
    let _ = app.emit(
        "index-event",
        serde_json::json!({
            "event_type": "done",
            "data": format!("索引完成：{total} 个文件，{symbol_count} 个符号"),
            "symbols": all_symbols,
        }),
    );

    Ok(())
}

/// 从源码中提取符号（简单正则方式）。
fn extract_symbols(content: &str, ext: &str, file: &str) -> Vec<SymbolInfo> {
    let mut symbols = Vec::new();
    let file_name = file.split('/').next_back().unwrap_or(file);

    let patterns: &[(&str, &str)] = match ext {
        "py" => &[
            (r"^\s*class\s+(\w+)", "class"),
            (r"^\s*def\s+(\w+)", "function"),
            (r"^\s*async\s+def\s+(\w+)", "async_function"),
        ],
        "rs" => &[
            (r"^\s*(pub\s+)?(async\s+)?fn\s+(\w+)", "function"),
            (r"^\s*(pub\s+)?struct\s+(\w+)", "struct"),
            (r"^\s*(pub\s+)?enum\s+(\w+)", "enum"),
            (r"^\s*(pub\s+)?trait\s+(\w+)", "trait"),
            (r"^\s*impl\s+(\w+)", "impl"),
        ],
        "js" | "ts" => &[
            (r"^\s*(export\s+)?(async\s+)?function\s+(\w+)", "function"),
            (r"^\s*(export\s+)?class\s+(\w+)", "class"),
            (r"^\s*(export\s+)?const\s+(\w+)", "const"),
        ],
        "go" => &[
            (r"^\s*func\s+(\w+)", "function"),
            (r"^\s*type\s+(\w+)\s+struct", "struct"),
            (r"^\s*type\s+(\w+)\s+interface", "interface"),
        ],
        "java" => &[
            (r"^\s*(public|private|protected)?\s*class\s+(\w+)", "class"),
            (r"^\s*(public|private|protected)?\s*.*\s+(\w+)\s*\(", "method"),
        ],
        _ => &[],
    };

    for (line_num, line) in content.lines().enumerate() {
        for (pattern, kind) in patterns {
            if let Some(name) = regex_extract(pattern, line) {
                symbols.push(SymbolInfo {
                    name: name.clone(),
                    kind: kind.to_string(),
                    file: file_name.to_string(),
                    line: (line_num + 1) as u32,
                });
            }
        }
    }

    symbols
}

/// 从正则模式中提取最后一个捕获组。
fn regex_extract(pattern: &str, text: &str) -> Option<String> {
    // 简单实现：用 regex crate（已在主项目依赖中）
    // 这里用字符串匹配的简化版本避免引入 regex 依赖到 Tauri
    let tokens: Vec<&str> = pattern.split_whitespace().collect();
    let keywords: Vec<&str> = tokens.iter()
        .filter(|t| matches!(**t, "class" | "def" | "fn" | "struct" | "enum" | "trait" | "impl" | "function" | "const" | "func" | "type" | "interface"))
        .cloned()
        .collect();

    for kw in keywords {
        if let Some(pos) = text.find(kw) {
            let after = &text[pos + kw.len()..];
            let trimmed = after.trim_start();
            // 提取标识符
            let name: String = trimmed.chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() && name.len() > 1 {
                return Some(name);
            }
        }
    }
    None
}

/// 搜索符号（在已索引的符号中搜索）。
#[tauri::command]
pub async fn search_symbols(
    root_path: String,
    query: String,
) -> Result<Vec<SymbolInfo>, String> {

    let root = Path::new(&root_path);
    let mut results: Vec<SymbolInfo> = Vec::new();
    let query_lower = query.to_lowercase();
    let code_exts = ["py", "rs", "js", "ts", "go", "java", "c", "cpp"];

    let mut queue: VecDeque<std::path::PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());

    while let Some(dir) = queue.pop_front() {
        if results.len() >= 50 { break; }
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') { continue; }
            let path = entry.path();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                if matches!(name.as_str(), "node_modules" | "target" | "__pycache__" | ".git" | "dist" | "build") {
                    continue;
                }
                queue.push_back(path);
            } else {
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if code_exts.contains(&ext) {
                    let file_path = path.to_string_lossy().to_string();
                    if let Ok(content) = std::fs::read_to_string(&path) {
                        let file_name = name.clone();
                        let symbols = extract_symbols(&content, ext, &file_path);
                        for sym in symbols {
                            if sym.name.to_lowercase().contains(&query_lower) {
                                results.push(SymbolInfo {
                                    name: sym.name,
                                    kind: sym.kind,
                                    file: file_name.clone(),
                                    line: sym.line,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(results)
}

// ---------------------------------------------------------------------------
// 调试器命令（Python debugpy 集成）
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
#[allow(dead_code)]
pub struct DebugBreakpoint {
    pub file: String,
    pub line: u32,
}

#[derive(Serialize, Deserialize, Clone)]
#[allow(dead_code)]
pub struct DebugStackFrame {
    pub function: String,
    pub file: String,
    pub line: u32,
}

#[derive(Serialize, Deserialize, Clone)]
#[allow(dead_code)]
pub struct DebugVariable {
    pub name: String,
    pub value: String,
    pub var_type: String,
}

/// 启动 Python 调试会话。
#[tauri::command]
pub async fn debug_start_python(
    app: AppHandle,
    script_path: String,
    args: Vec<String>,
    cwd: Option<String>,
) -> Result<(), String> {
    let script = Path::new(&script_path);
    if !script.exists() {
        return Err(format!("脚本不存在: {script_path}"));
    }

    let mut cmd = tokio::process::Command::new("python3");
    cmd.arg(&script_path).args(&args)
        .stdout(Stdio::piped()).stderr(Stdio::piped());

    if let Some(dir) = &cwd { cmd.current_dir(dir); }

    let mut child = cmd.spawn().map_err(|e| format!("启动调试失败: {e}"))?;
    let stdout = child.stdout.take().ok_or("无法获取 stdout")?;
    let stderr = child.stderr.take();

    let app_clone = app.clone();
    tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut reader = stdout;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let data = String::from_utf8_lossy(&buf[..n]).to_string();
                    let _ = app_clone.emit("debug-output",
                        serde_json::json!({ "channel": "stdout", "data": data }));
                }
                Err(_) => break,
            }
        }
    });

    if let Some(mut stderr) = stderr {
        let app_clone2 = app.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        let data = String::from_utf8_lossy(&buf[..n]).to_string();
                        let _ = app_clone2.emit("debug-output",
                            serde_json::json!({ "channel": "stderr", "data": data }));
                    }
                    Err(_) => break,
                }
            }
        });
    }

    let status = child.wait().await.map_err(|e| format!("等待进程失败: {e}"))?;
    let _ = app.emit("debug-output",
        serde_json::json!({ "channel": "exit",
            "data": format!("进程退出，返回码: {}", status.code().unwrap_or(-1)) }));
    Ok(())
}

/// 运行测试（pytest）。
#[tauri::command]
pub async fn debug_run_tests(
    app: AppHandle,
    test_path: String,
    cwd: Option<String>,
) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new("python3");
    cmd.args(["-m", "pytest", "-v", &test_path])
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(dir) = &cwd { cmd.current_dir(dir); }

    let mut child = cmd.spawn().map_err(|e| format!("启动测试失败: {e}"))?;
    let stdout = child.stdout.take().ok_or("无法获取 stdout")?;
    let stderr = child.stderr.take();

    let app_clone = app.clone();
    tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut reader = stdout;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let data = String::from_utf8_lossy(&buf[..n]).to_string();
                    let _ = app_clone.emit("debug-output",
                        serde_json::json!({ "channel": "stdout", "data": data }));
                }
                Err(_) => break,
            }
        }
    });

    if let Some(mut stderr) = stderr {
        let app_clone2 = app.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        let data = String::from_utf8_lossy(&buf[..n]).to_string();
                        let _ = app_clone2.emit("debug-output",
                            serde_json::json!({ "channel": "stderr", "data": data }));
                    }
                    Err(_) => break,
                }
            }
        });
    }

    let _ = child.wait().await;
    let _ = app.emit("debug-output",
        serde_json::json!({ "channel": "exit", "data": "测试完成" }));
    Ok(())
}

// ---------------------------------------------------------------------------
// 全局搜索命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
pub struct SearchResult {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub text: String,
    pub before: String,
    pub after: String,
}

/// 全局搜索（grep 风格）。
#[tauri::command]
pub async fn global_search(
    root_path: String,
    query: String,
    case_sensitive: bool,
    regex_mode: bool,
) -> Result<Vec<SearchResult>, String> {
    let root = Path::new(&root_path);
    if !root.is_dir() {
        return Err(format!("不是目录: {root_path}"));
    }

    let mut results: Vec<SearchResult> = Vec::new();
    let max_results = 200;
    let query_lower = query.to_lowercase();

    let code_exts = [
        "py", "rs", "js", "ts", "tsx", "jsx", "vue", "html", "css", "scss",
        "json", "md", "xml", "yaml", "yml", "toml", "sh", "go", "java",
        "c", "cpp", "h", "sql", "txt",
    ];

    let mut queue: VecDeque<std::path::PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());

    while let Some(dir) = queue.pop_front() {
        if results.len() >= max_results {
            break;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            if results.len() >= max_results {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                if matches!(name.as_str(),
                    "node_modules" | "target" | "__pycache__" | ".git" | "dist" | "build" | ".venv" | "venv"
                ) {
                    continue;
                }
                queue.push_back(path);
            } else {
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if !code_exts.contains(&ext) {
                    continue;
                }
                let file_path = path.to_string_lossy().to_string();
                if let Ok(content) = std::fs::read_to_string(&path) {
                    for (line_num, line) in content.lines().enumerate() {
                        if results.len() >= max_results {
                            break;
                        }
                        let matched = if case_sensitive {
                            if regex_mode {
                                simple_regex_match(line, &query)
                            } else {
                                line.contains(&query)
                            }
                        } else {
                            if regex_mode {
                                simple_regex_match(&line.to_lowercase(), &query_lower)
                            } else {
                                line.to_lowercase().contains(&query_lower)
                            }
                        };
                        if matched {
                            let col = if case_sensitive {
                                line.find(&query).unwrap_or(0)
                            } else {
                                line.to_lowercase().find(&query_lower).unwrap_or(0)
                            };
                            // 提取前后文
                            let chars: Vec<char> = line.chars().collect();
                            let col_char = chars.iter().take(col).map(|c| *c).collect::<String>().chars().count();
                            let before: String = chars.iter().rev().skip(chars.len().saturating_sub(col_char)).take(30).copied().collect::<Vec<_>>().iter().rev().collect();
                            let after: String = chars.iter().skip(col_char).take(60).collect();
                            results.push(SearchResult {
                                file: file_path.replace(&format!("{}/", root_path), ""),
                                line: (line_num + 1) as u32,
                                column: col as u32 + 1,
                                text: line.trim().to_string(),
                                before,
                                after,
                            });
                        }
                    }
                }
            }
        }
    }

    Ok(results)
}

/// 简单的正则匹配（仅支持 .* 和基础字符）。
fn simple_regex_match(text: &str, pattern: &str) -> bool {
    let cleaned = pattern.replace(".*", "").replace(".", "");
    if cleaned.is_empty() { return true; }
    text.contains(&cleaned)
}

// ---------------------------------------------------------------------------
// Agent 管理命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
pub struct AgentInfo {
    pub name: String,
    pub description: String,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub system_prompt: String,
    pub is_builtin: bool,
    pub is_subagent: bool,
}

/// 列出所有 Agent（内置 + 自定义）。
#[tauri::command]
pub async fn list_agents() -> Result<Vec<AgentInfo>, String> {
    let mut agents = Vec::new();

    // 内置 agents
    agents.push(AgentInfo {
        name: "build".into(),
        description: "全权限构建模式 — 读写文件、运行命令".into(),
        model: None,
        provider: None,
        system_prompt: "Full-access build agent.".into(),
        is_builtin: true,
        is_subagent: false,
    });
    agents.push(AgentInfo {
        name: "plan".into(),
        description: "只读规划模式 — 探查代码并生成计划".into(),
        model: None,
        provider: None,
        system_prompt: "Read-only plan agent.".into(),
        is_builtin: true,
        is_subagent: false,
    });
    agents.push(AgentInfo {
        name: "general".into(),
        description: "通用助手 — 回答问题、提供建议".into(),
        model: None,
        provider: None,
        system_prompt: "General assistant.".into(),
        is_builtin: true,
        is_subagent: false,
    });
    agents.push(AgentInfo {
        name: "explore".into(),
        description: "代码探索 — 快速浏览项目结构".into(),
        model: None,
        provider: None,
        system_prompt: "Code explorer subagent.".into(),
        is_builtin: true,
        is_subagent: true,
    });

    // 自定义 agents（从 .dtcloud-code/agents/ 加载）
    let home = std::env::var("HOME").unwrap_or_default();
    let custom_dirs = [
        format!("{home}/.dtcloud-code/agents"),
        ".dtcloud-code/agents".to_string(),
    ];

    for dir in &custom_dirs {
        let dir_path = Path::new(dir);
        if !dir_path.is_dir() {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(dir_path) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.ends_with(".md") {
                    continue;
                }
                let agent_name = name.trim_end_matches(".md").to_string();
                let content = std::fs::read_to_string(&path).unwrap_or_default();
                let (desc, model, provider, prompt) = parse_agent_md(&content);
                agents.push(AgentInfo {
                    name: agent_name,
                    description: desc,
                    model,
                    provider,
                    system_prompt: prompt,
                    is_builtin: false,
                    is_subagent: false,
                });
            }
        }
    }

    Ok(agents)
}

/// 解析 agent markdown 文件（frontmatter + body）。
fn parse_agent_md(content: &str) -> (String, Option<String>, Option<String>, String) {
    let mut desc = String::new();
    let mut model = None;
    let mut provider = None;
    let mut prompt = String::new();

    if content.starts_with("---") {
        let parts: Vec<&str> = content.splitn(3, "---").collect();
        if parts.len() >= 3 {
            let frontmatter = parts[1];
            prompt = parts[2].trim().to_string();
            for line in frontmatter.lines() {
                let line = line.trim();
                if let Some(v) = line.strip_prefix("description:") {
                    desc = v.trim().trim_matches('"').to_string();
                } else if let Some(v) = line.strip_prefix("model:") {
                    model = Some(v.trim().trim_matches('"').to_string());
                } else if let Some(v) = line.strip_prefix("provider:") {
                    provider = Some(v.trim().trim_matches('"').to_string());
                }
            }
        }
    } else {
        prompt = content.to_string();
        // 第一段作为描述
        desc = content.lines().next().unwrap_or("").trim().to_string();
    }

    (desc, model, provider, prompt)
}

/// 创建自定义 Agent。
#[tauri::command]
pub async fn create_agent(
    name: String,
    description: String,
    system_prompt: String,
    model: Option<String>,
) -> Result<(), String> {
    let dir = ".dtcloud-code/agents";
    std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败: {e}"))?;

    let path = format!("{dir}/{name}.md");
    let mut content = String::new();
    content.push_str("---\n");
    content.push_str(&format!("description: \"{description}\"\n"));
    if let Some(m) = &model {
        content.push_str(&format!("model: \"{m}\"\n"));
    }
    content.push_str("---\n\n");
    content.push_str(&system_prompt);

    std::fs::write(&path, content).map_err(|e| format!("写入失败: {e}"))?;
    Ok(())
}

/// 删除自定义 Agent。
#[tauri::command]
pub async fn delete_agent(name: String) -> Result<(), String> {
    let path = format!(".dtcloud-code/agents/{name}.md");
    if Path::new(&path).exists() {
        std::fs::remove_file(&path).map_err(|e| format!("删除失败: {e}"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 子智能体 Subagent 命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
#[allow(dead_code)]
pub struct SubagentTask {
    pub id: String,
    pub name: String,
    pub task: String,
    pub status: String,
    pub result: String,
}

/// 调用子智能体执行特定任务。
///
/// 子智能体在独立上下文中运行，适合模块化任务。
#[tauri::command]
pub async fn subagent_run(
    app: AppHandle,
    agent_name: String,
    task: String,
) -> Result<(), String> {
    let task_id = format!("sub-{}", std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis());

    let _ = app.emit(
        "subagent-event",
        serde_json::json!({
            "event_type": "start",
            "id": task_id,
            "agent": agent_name,
            "task": task,
        }),
    );

    // 根据子 Agent 类型选择系统提示
    let system_prompt = match agent_name.as_str() {
        "search" => "You are a code search subagent. Find relevant code, files, and symbols. Report findings concisely.",
        "review" => "You are a code review subagent. Review code for bugs, security issues, and best practices.",
        "test" => "You are a testing subagent. Write and run tests for the given code.",
        "docs" => "You are a documentation subagent. Generate or improve documentation.",
        "security" => "You are a security audit subagent. Identify security vulnerabilities.",
        _ => "You are a helpful subagent. Complete the assigned task.",
    };

    let state = app.state::<AppState>();
    let (provider, registry) = build_agent_components(&state.mcp_manager).await?;

    let session_id = dtcloud_code_core::session_store::new_session_id();
    let full_prompt = dtcloud_code_core::project_instructions::build_system_prompt(system_prompt);

    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: 5,
        system_prompt: full_prompt,
        session_id,
        max_subagent_depth: 0,
        context_window: 0,
        auto_mode: false,
    };

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();
    let mut agent = dtcloud_code_core::agent::Agent::new(provider, registry, agent_config)
        .with_chunk_sender(tx);

    // 只读沙箱（子 Agent 默认只读）
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| ".".into());
    let sandbox = dtcloud_code_permission::Sandbox::from_config(&cwd, &[], &[], &[]);
    agent = agent.with_sandbox(Some(Arc::new(sandbox)));

    // 转发事件
    let app_fwd = app.clone();
    let task_id_clone = task_id.clone();
    let forwarder = tokio::spawn(async move {
        use dtcloud_code_core::agent::StreamEvent;
        let mut full_text = String::new();
        while let Some(event) = rx.recv().await {
            match event {
                StreamEvent::TextDelta(t) => {
                    full_text.push_str(&t);
                    let _ = app_fwd.emit(
                        "subagent-event",
                        serde_json::json!({
                            "event_type": "text",
                            "id": task_id_clone,
                            "data": t,
                        }),
                    );
                }
                StreamEvent::Done => {
                    let _ = app_fwd.emit(
                        "subagent-event",
                        serde_json::json!({
                            "event_type": "done",
                            "id": task_id_clone,
                            "result": full_text,
                        }),
                    );
                }
                StreamEvent::Error(e) => {
                    let _ = app_fwd.emit(
                        "subagent-event",
                        serde_json::json!({
                            "event_type": "error",
                            "id": task_id_clone,
                            "data": e,
                        }),
                    );
                }
                _ => {}
            }
        }
    });

    let _ = agent.run(&task).await;
    let _ = forwarder.await;

    Ok(())
}

/// 列出可用的子智能体类型。
#[tauri::command]
pub async fn list_subagents() -> Result<Vec<serde_json::Value>, String> {
    Ok(vec![
        serde_json::json!({ "name": "search", "icon": "🔍", "desc": "代码搜索 — 快速定位代码、文件、符号" }),
        serde_json::json!({ "name": "review", "icon": "🔬", "desc": "代码审查 — 检查 bug、安全、最佳实践" }),
        serde_json::json!({ "name": "test", "icon": "🧪", "desc": "测试生成 — 编写和运行测试" }),
        serde_json::json!({ "name": "docs", "icon": "📖", "desc": "文档生成 — 创建或改进文档" }),
        serde_json::json!({ "name": "security", "icon": "🔐", "desc": "安全审计 — 识别安全漏洞" }),
    ])
}

// ---------------------------------------------------------------------------
// Skills 技能管理命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    pub namespace: String,
    pub source: String,
    pub content: String,
}

/// 列出所有已加载的 Skills。
#[tauri::command]
pub async fn list_skills() -> Result<Vec<SkillInfo>, String> {
    let mut skills = Vec::new();

    // 1. 内置技能（编译时嵌入）
    let builtin = dtcloud_code_core::builtin_skills::BuiltinSkills::get_all();
    for (path, content) in builtin {
        // 路径格式: "dtcloud-module-dev/SKILL.md"
        let name = path.trim_end_matches("/SKILL.md").replace('/', ".");
        let desc = parse_skill_description(&content);
        skills.push(SkillInfo {
            name,
            description: desc,
            namespace: "builtin".to_string(),
            source: "builtin".to_string(),
            content,
        });
    }

    // 2. 文件系统技能（global + project）
    let home = std::env::var("HOME").unwrap_or_default();
    let skill_dirs = [
        (format!("{home}/.dtcloud-code/skills"), "global"),
        (".dtcloud-code/skills".to_string(), "project"),
    ];
    for (dir, source) in &skill_dirs {
        let dir_path = Path::new(dir);
        if !dir_path.is_dir() {
            continue;
        }
        scan_skills_dir(dir_path, source, "", &mut skills);
    }

    Ok(skills)
}

/// 递归扫描 skills 目录。
fn scan_skills_dir(dir: &Path, source: &str, prefix: &str, out: &mut Vec<SkillInfo>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();

            if path.is_dir() {
                let new_prefix = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
                scan_skills_dir(&path, source, &new_prefix, out);
            } else if name.ends_with(".md") {
                let skill_name = name.trim_end_matches(".md");
                let full_name = if prefix.is_empty() { skill_name.to_string() } else { format!("{prefix}/{skill_name}") };
                let content = std::fs::read_to_string(&path).unwrap_or_default();
                let desc = parse_skill_description(&content);
                out.push(SkillInfo {
                    name: full_name,
                    description: desc,
                    namespace: prefix.to_string(),
                    source: source.to_string(),
                    content,
                });
            }
        }
    }
}

/// 从 SKILL.md 内容提取描述（frontmatter 的 description 字段）。
fn parse_skill_description(content: &str) -> String {
    if content.starts_with("---") {
        let parts: Vec<&str> = content.splitn(3, "---").collect();
        if parts.len() >= 3 {
            let frontmatter = parts[1];
            for line in frontmatter.lines() {
                if let Some(v) = line.trim().strip_prefix("description:") {
                    return v.trim().trim_matches('"').to_string();
                }
            }
        }
    }
    // 第一段非空行作为描述
    content
        .lines()
        .skip_while(|l| l.trim().is_empty() || l.starts_with("---"))
        .next()
        .unwrap_or("")
        .trim_start_matches("# ")
        .to_string()
}

/// 创建新 Skill。
#[tauri::command]
pub async fn create_skill(
    name: String,
    description: String,
    content: String,
) -> Result<(), String> {
    let dir = ".dtcloud-code/skills";
    std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败: {e}"))?;

    let path = format!("{dir}/{name}.md");
    let full = format!(
        "---\ndescription: \"{description}\"\n---\n\n{content}"
    );
    std::fs::write(&path, full).map_err(|e| format!("写入失败: {e}"))?;
    Ok(())
}

/// 删除 Skill。
#[tauri::command]
pub async fn delete_skill(name: String) -> Result<(), String> {
    let path = format!(".dtcloud-code/skills/{name}.md");
    if Path::new(&path).exists() {
        std::fs::remove_file(&path).map_err(|e| format!("删除失败: {e}"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Rules 规则管理命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
pub struct RuleFile {
    pub name: String,
    pub path: String,
    pub source: String,
    pub content: String,
}

/// 列出所有规则文件（AGENTS.md / CLAUDE.md / .cursorrules 等）。
#[tauri::command]
pub async fn list_rules() -> Result<Vec<RuleFile>, String> {
    let mut rules = Vec::new();
    let home = std::env::var("HOME").unwrap_or_default();

    // 全局规则
    let global_candidates = [
        (format!("{home}/.dtcloud-code/AGENTS.md"), "global"),
        (format!("{home}/.dtcloud-code/CLAUDE.md"), "global"),
    ];

    for (path, source) in &global_candidates {
        let p = Path::new(path);
        if p.exists() {
            let content = std::fs::read_to_string(p).unwrap_or_default();
            rules.push(RuleFile {
                name: p.file_name().unwrap_or_default().to_string_lossy().to_string(),
                path: path.clone(),
                source: source.to_string(),
                content,
            });
        }
    }

    // 项目规则
    let project_candidates = [
        ("AGENTS.md", "project"),
        ("CLAUDE.md", "project"),
        (".cursorrules", "project"),
        (".dtcloud-code.md", "project"),
    ];

    for (name, source) in &project_candidates {
        let p = Path::new(name);
        if p.exists() {
            let content = std::fs::read_to_string(p).unwrap_or_default();
            rules.push(RuleFile {
                name: name.to_string(),
                path: name.to_string(),
                source: source.to_string(),
                content,
            });
        }
    }

    Ok(rules)
}

/// 保存规则文件。
#[tauri::command]
pub async fn save_rule(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, content).map_err(|e| format!("保存失败: {e}"))?;
    Ok(())
}

/// 创建新规则文件。
#[tauri::command]
pub async fn create_rule(name: String, content: String) -> Result<(), String> {
    let path = if name.ends_with(".md") { name.clone() } else { format!("{name}.md") };
    if Path::new(&path).exists() {
        return Err(format!("规则文件已存在: {path}"));
    }
    std::fs::write(&path, content).map_err(|e| format!("创建失败: {e}"))?;
    Ok(())
}

/// 删除规则文件（仅项目级可删）。
#[tauri::command]
pub async fn delete_rule(path: String) -> Result<(), String> {
    if Path::new(&path).exists() {
        std::fs::remove_file(&path).map_err(|e| format!("删除失败: {e}"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Memories 记忆管理命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
pub struct MemoryEntry {
    pub key: String,
    pub value: String,
}

/// 列出所有记忆。
#[tauri::command]
pub async fn list_memories() -> Result<Vec<MemoryEntry>, String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let db_path = format!("{home}/.dtcloud-code/memory.db");

    if !Path::new(&db_path).exists() {
        return Ok(Vec::new());
    }

    // 用 SQLite 读取记忆
    let conn = rusqlite::Connection::open(&db_path)
        .map_err(|e| format!("打开数据库失败: {e}"))?;

    let mut stmt = conn
        .prepare("SELECT key, value FROM memory ORDER BY key")
        .map_err(|e| format!("查询失败: {e}"))?;

    let entries = stmt
        .query_map([], |row| {
            Ok(MemoryEntry {
                key: row.get(0)?,
                value: row.get(1)?,
            })
        })
        .map_err(|e| format!("查询失败: {e}"))?
        .filter_map(|r| r.ok())
        .collect();

    Ok(entries)
}

/// 添加或更新记忆。
#[tauri::command]
pub async fn set_memory(key: String, value: String) -> Result<(), String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = format!("{home}/.dtcloud-code");
    std::fs::create_dir_all(&dir).ok();
    let db_path = format!("{dir}/memory.db");

    let conn = rusqlite::Connection::open(&db_path)
        .map_err(|e| format!("打开数据库失败: {e}"))?;

    conn.execute(
        "CREATE TABLE IF NOT EXISTS memory (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )
    .map_err(|e| format!("建表失败: {e}"))?;

    conn.execute(
        "INSERT OR REPLACE INTO memory (key, value) VALUES (?1, ?2)",
        rusqlite::params![key, value],
    )
    .map_err(|e| format!("写入失败: {e}"))?;

    Ok(())
}

/// 删除记忆。
#[tauri::command]
pub async fn delete_memory(key: String) -> Result<(), String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let db_path = format!("{home}/.dtcloud-code/memory.db");

    if !Path::new(&db_path).exists() {
        return Ok(());
    }

    let conn = rusqlite::Connection::open(&db_path)
        .map_err(|e| format!("打开数据库失败: {e}"))?;

    conn.execute("DELETE FROM memory WHERE key = ?1", rusqlite::params![key])
        .map_err(|e| format!("删除失败: {e}"))?;

    Ok(())
}

// ---------------------------------------------------------------------------
// MCP Server 管理命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
pub struct McpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: std::collections::HashMap<String, String>,
    pub source: String,
}

/// 列出已安装的 MCP 插件。
#[tauri::command]
pub async fn list_mcp_servers() -> Result<Vec<McpServer>, String> {
    let mut servers = Vec::new();
    let home = std::env::var("HOME").unwrap_or_default();

    let plugin_dirs = [
        (format!("{home}/.dtcloud-code/plugins"), "global"),
        (".dtcloud-code/plugins".to_string(), "project"),
    ];

    for (dir, source) in &plugin_dirs {
        let dir_path = Path::new(dir);
        if !dir_path.is_dir() {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(dir_path) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                // 检查是否有 manifest.json 或 plugin.json
                let manifest = path.join("manifest.json");
                let plugin_json = path.join("plugin.json");
                let config_file = if manifest.exists() { manifest } else if plugin_json.exists() { plugin_json } else { continue };

                if let Ok(content) = std::fs::read_to_string(&config_file) {
                    if let Ok(json) = serde_json::from_str::<serde_json::Value>(&content) {
                        let command = json.get("command").and_then(|c| c.as_str()).unwrap_or("").to_string();
                        let args: Vec<String> = json
                            .get("args")
                            .and_then(|a| a.as_array())
                            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                            .unwrap_or_default();
                        servers.push(McpServer {
                            name,
                            command,
                            args,
                            env: std::collections::HashMap::new(),
                            source: source.to_string(),
                        });
                    }
                }
            }
        }
    }

    Ok(servers)
}

/// 安装 MCP 插件（从 git 仓库克隆）。
#[tauri::command]
pub async fn install_mcp_server(git_url: String, name: Option<String>) -> Result<(), String> {
    let plugin_name = name.unwrap_or_else(|| {
        git_url
            .trim_end_matches(".git")
            .rsplit('/')
            .next()
            .unwrap_or("plugin")
            .to_string()
    });

    let dir = ".dtcloud-code/plugins";
    std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败: {e}"))?;

    let target = format!("{dir}/{plugin_name}");
    if Path::new(&target).exists() {
        return Err(format!("插件已存在: {plugin_name}"));
    }

    let status = std::process::Command::new("git")
        .args(["clone", "--depth", "1", &git_url, &target])
        .status()
        .map_err(|e| format!("git clone 失败: {e}"))?;

    if !status.success() {
        return Err(format!("克隆失败: {git_url}"));
    }

    Ok(())
}

/// 卸载 MCP 插件。
#[tauri::command]
pub async fn uninstall_mcp_server(name: String) -> Result<(), String> {
    let targets = [
        format!(".dtcloud-code/plugins/{name}"),
        format!("{}/.dtcloud-code/plugins/{name}", std::env::var("HOME").unwrap_or_default()),
    ];

    for target in &targets {
        if Path::new(target).exists() {
            std::fs::remove_dir_all(target).map_err(|e| format!("删除失败: {e}"))?;
            return Ok(());
        }
    }

    Err(format!("插件不存在: {name}"))
}

// ---------------------------------------------------------------------------
// 多任务并行命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
pub struct TaskInfo {
    pub id: String,
    pub title: String,
    pub status: String,
    pub progress: f32,
    pub created_at: u64,
}

/// 全局任务列表（进程内存中）。
static TASKS: once_cell::sync::Lazy<
    tokio::sync::RwLock<std::collections::HashMap<String, TaskInfo>>,
> = once_cell::sync::Lazy::new(|| tokio::sync::RwLock::new(std::collections::HashMap::new()));

static TASK_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 创建并行任务。
#[tauri::command]
pub async fn task_create(
    app: AppHandle,
    title: String,
    prompt: String,
) -> Result<String, String> {
    let id = format!("task-{}", TASK_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    let task = TaskInfo {
        id: id.clone(),
        title: title.clone(),
        status: "running".into(),
        progress: 0.0,
        created_at: now,
    };

    TASKS.write().await.insert(id.clone(), task);

    let _ = app.emit(
        "task-event",
        serde_json::json!({ "event_type": "created", "id": id, "title": title }),
    );

    // 后台运行 AI 任务
    let task_id = id.clone();
    let task_prompt = prompt.clone();
    let _task_title = title.clone();
    let app_clone = app.clone();

    tokio::spawn(async move {
        let state = app_clone.state::<AppState>();
        let (provider, registry) = match build_agent_components(&state.mcp_manager).await {
            Ok(v) => v,
            Err(e) => {
                update_task_status(&task_id, "error", 0.0).await;
                let _ = app_clone.emit("task-event", serde_json::json!({
                    "event_type": "error", "id": task_id, "data": e
                }));
                return;
            }
        };

        let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
            "You are DTCloud 编程智能体. Complete the assigned task efficiently."
        );

        let agent_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: 10,
            system_prompt,
            session_id: dtcloud_code_core::session_store::new_session_id(),
            max_subagent_depth: 1,
            context_window: 0,
            auto_mode: false,
        };

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();
        let mut agent = dtcloud_code_core::agent::Agent::new(provider, registry, agent_config)
            .with_chunk_sender(tx);

        // 转发事件
        let app_fwd = app_clone.clone();
        let fwd_id = task_id.clone();
        let forwarder = tokio::spawn(async move {
            use dtcloud_code_core::agent::StreamEvent;
            let mut text = String::new();
            while let Some(event) = rx.recv().await {
                match event {
                    StreamEvent::TextDelta(t) => { text.push_str(&t); }
                    StreamEvent::Done => {
                        let _ = app_fwd.emit("task-event", serde_json::json!({
                            "event_type": "done", "id": fwd_id, "result": text
                        }));
                    }
                    StreamEvent::Error(e) => {
                        let _ = app_fwd.emit("task-event", serde_json::json!({
                            "event_type": "error", "id": fwd_id, "data": e
                        }));
                    }
                    _ => {}
                }
            }
        });

        // 更新进度
        update_task_status(&task_id, "running", 0.3).await;
        let _ = app_clone.emit("task-event", serde_json::json!({
            "event_type": "progress", "id": task_id, "progress": 0.3
        }));

        let _ = agent.run(&task_prompt).await;
        let _ = forwarder.await;

        update_task_status(&task_id, "done", 1.0).await;
        let _ = app_clone.emit("task-event", serde_json::json!({
            "event_type": "progress", "id": task_id, "progress": 1.0
        }));
    });

    Ok(id)
}

async fn update_task_status(id: &str, status: &str, progress: f32) {
    let mut tasks = TASKS.write().await;
    if let Some(task) = tasks.get_mut(id) {
        task.status = status.into();
        task.progress = progress;
    }
}

/// 列出所有任务。
#[tauri::command]
pub async fn list_tasks() -> Result<Vec<TaskInfo>, String> {
    let tasks = TASKS.read().await;
    let mut list: Vec<TaskInfo> = tasks.values().cloned().collect();
    list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(list)
}

/// 删除任务。
#[tauri::command]
pub async fn delete_task(id: String) -> Result<(), String> {
    TASKS.write().await.remove(&id);
    Ok(())
}

// ---------------------------------------------------------------------------
// Figma 设计还原命令
// ---------------------------------------------------------------------------

/// 将 Figma 设计 URL 发送给 AI，生成代码。
///
/// 接收 Figma 文件/Frame URL，用 AI 解析设计并生成对应的代码。
#[tauri::command]
pub async fn figma_to_code(
    app: AppHandle,
    figma_url: String,
    framework: String,
    component_only: bool,
) -> Result<(), String> {
    // 验证 URL
    if !figma_url.contains("figma.com") {
        return Err("不是有效的 Figma URL".into());
    }

    let _ = app.emit(
        "figma-event",
        serde_json::json!({ "event_type": "status", "data": "正在分析 Figma 设计..." }),
    );

    // 加载配置
    let config = dtcloud_code_config::loader::load_or_auto(None);
    if config.providers.is_empty() {
        return Err("未配置 API key".into());
    }

    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

    let provider_entry = config.providers.iter()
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
    };

    let api_key = if !provider_cfg.api_key.is_empty() {
        provider_cfg.api_key.clone()
    } else if !provider_cfg.api_key_env.is_empty() {
        std::env::var(&provider_cfg.api_key_env).unwrap_or_default()
    } else {
        String::new()
    };
    if api_key.is_empty() {
        return Err("API key 未配置".into());
    }

    let base_url = provider_cfg.base_url.trim_end_matches('/').to_string();
    let model = provider_cfg.model.clone();

    let component_hint = if component_only {
        "只生成选中的单个组件代码"
    } else {
        "生成完整页面的代码"
    };

    let prompt = format!(
        "你是一位资深前端工程师。请根据以下 Figma 设计信息，生成 {framework} 代码。\n\n\
         ## Figma 设计\n\
         URL: {figma_url}\n\n\
         ## 要求\n\
         - {component_hint}\n\
         - 使用 {framework} 框架的最佳实践\n\
         - 响应式设计\n\
         - 语义化 HTML\n\
         - 清晰的 CSS 类名\n\
         - 完整可运行的代码\n\n\
         ## 输出格式\n\
         ```{fw_ext}\n// 生成的代码\n```\n\n\
         如果无法直接访问 Figma URL，请根据常见的 Figma 设计模式，\n\
         生成一个通用的、美观的 {framework} 组件/页面模板。",
        fw_ext = match framework.as_str() {
            "vue" => "vue",
            "react" => "tsx",
            "html" => "html",
            _ => "html",
        }
    );

    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": "你是一位资深前端工程师，擅长将 Figma 设计还原为高质量代码。"},
            {"role": "user", "content": prompt}
        ],
        "max_tokens": 4000,
        "temperature": 0.3,
        "stream": false,
    });

    let _ = app.emit(
        "figma-event",
        serde_json::json!({ "event_type": "status", "data": "AI 正在生成代码..." }),
    );

    let client = reqwest::Client::new();
    let url = format!("{base_url}/chat/completions");

    let resp = client
        .post(&url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("请求失败: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("API 错误 {status}: {text}"));
    }

    let json: serde_json::Value = resp.json().await.map_err(|e| format!("解析失败: {e}"))?;

    let code = json
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("生成失败")
        .to_string();

    let _ = app.emit(
        "figma-event",
        serde_json::json!({ "event_type": "result", "data": code }),
    );
    let _ = app.emit(
        "figma-event",
        serde_json::json!({ "event_type": "done", "data": "" }),
    );

    Ok(())
}

// ---------------------------------------------------------------------------
// SSH 远程开发命令
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone)]
pub struct SshConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub name: String,
}

/// 测试 SSH 连接。
#[tauri::command]
pub async fn ssh_test(host: String, port: u16, user: String, password: Option<String>) -> Result<String, String> {
    let target = if user.is_empty() { host.clone() } else { format!("{user}@{host}") };
    
    let output = if let Some(ref pwd) = password {
        // 密码认证：使用 sshpass
        std::process::Command::new("sshpass")
            .args(["-p", pwd, "ssh", "-p", &port.to_string(), "-o", "ConnectTimeout=5", "-o", "StrictHostKeyChecking=no", &target, "echo", "ok"])
            .output()
            .map_err(|e| format!("SSH 执行失败: {e}（如需密码认证，请先安装 sshpass: apt install sshpass）"))?
    } else {
        // 密钥认证
        std::process::Command::new("ssh")
            .args(["-p", &port.to_string(), "-o", "ConnectTimeout=5", "-o", "BatchMode=yes", &target, "echo", "ok"])
            .output()
            .map_err(|e| format!("SSH 执行失败: {e}（请确保已安装 ssh 客户端）"))?
    };

    if output.status.success() {
        Ok("连接成功".into())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if stderr.contains("Permission denied") {
            Err("认证失败（密码错误或密钥未配置）".into())
        } else if stderr.contains("Connection refused") {
            Err("连接被拒绝（请检查主机和端口）".into())
        } else if stderr.contains("Connection timed out") {
            Err("连接超时（请检查网络）".into())
        } else {
            Err(format!("连接失败: {stderr}"))
        }
    }
}

/// 在远程主机上执行命令。
#[tauri::command]
pub async fn ssh_exec(
    host: String,
    port: u16,
    user: String,
    command: String,
) -> Result<String, String> {
    let target = if user.is_empty() { host.clone() } else { format!("{user}@{host}") };
    let output = std::process::Command::new("ssh")
        .args(["-p", &port.to_string(), "-o", "BatchMode=yes", &target, &command])
        .output()
        .map_err(|e| format!("SSH 执行失败: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!("stderr: {stderr}"))
    }
}

/// 保存 SSH 配置。
#[tauri::command]
pub async fn ssh_save(name: String, host: String, port: u16, user: String) -> Result<(), String> {
    let dir = ".dtcloud-code/ssh";
    std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败: {e}"))?;
    let config = SshConfig { host, port, user, name: name.clone() };
    let json = serde_json::to_string_pretty(&config).map_err(|e| format!("序列化失败: {e}"))?;
    std::fs::write(format!("{dir}/{name}.json"), json).map_err(|e| format!("保存失败: {e}"))?;
    Ok(())
}

/// 删除 SSH 配置。
#[tauri::command]
pub async fn ssh_delete(name: String) -> Result<(), String> {
    // 防止路径遍历攻击
    if name.contains('/') || name.contains('\\') || name.contains("..") || name.is_empty() {
        return Err("无效的配置名称".to_string());
    }
    let dir = ".dtcloud-code/ssh";
    let path = format!("{dir}/{name}.json");
    if std::path::Path::new(&path).exists() {
        std::fs::remove_file(&path).map_err(|e| format!("删除失败: {e}"))?;
    }
    Ok(())
}

/// 列出已保存的 SSH 配置。
#[tauri::command]
pub async fn ssh_list() -> Result<Vec<SshConfig>, String> {
    let dir = ".dtcloud-code/ssh";
    let mut configs = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(content) = std::fs::read_to_string(entry.path()) {
                if let Ok(cfg) = serde_json::from_str::<SshConfig>(&content) {
                    configs.push(cfg);
                }
            }
        }
    }
    Ok(configs)
}

// ---------------------------------------------------------------------------
// Spec/Plan 工作流命令
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// DTCloud 专属命令
// ---------------------------------------------------------------------------

/// 创建 DTCloud 模块骨架。
#[tauri::command]
pub async fn dtcloud_create_module(
    module_name: String,
    target_dir: Option<String>,
) -> Result<String, String> {
    // 默认放到 DTCloud 框架的 addons_ai/ 目录，与官方 addons/ 区分。
    let target = target_dir.unwrap_or_else(|| {
        dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir()
            .to_string_lossy()
            .to_string()
    });
    let base = Path::new(&target).join(&module_name);
    let dirs = ["models", "views", "security", "data", "wizards", "report", "tests", "i18n", "static/description"];
    for d in &dirs {
        std::fs::create_dir_all(base.join(d)).map_err(|e| format!("创建目录失败: {e}"))?;
    }

    let dot_name = module_name.replace('_', ".");
    let manifest = format!(
        r#"# -*- coding: utf-8 -*-
{{
    'name': '{mod}',
    'version': '1.0.0',
    'depends': ['base'],
    'data': [
        'security/ir.model.access.csv',
        'views/{mod}_view.xml',
    ],
    'installable': True,
}}
"#, mod = module_name
    );
    std::fs::write(base.join("__manifest__.py"), manifest).map_err(|e| format!("{e}"))?;
    std::fs::write(base.join("__init__.py"), "from . import models\n").map_err(|e| format!("{e}"))?;
    std::fs::write(base.join("models").join("__init__.py"), format!("from . import {mod}\n", mod = module_name)).map_err(|e| format!("{e}"))?;

    let model_code = format!(
        r#"# -*- coding: utf-8 -*-
from dtcloud import models, fields

class {ClassName}(models.Model):
    _name = '{dot}'
    _description = '{mod}'

    name = fields.Char(string='Name', required=True)
"#, ClassName = module_name, dot = dot_name, mod = module_name
    );
    std::fs::write(base.join("models").join(format!("{module_name}.py")), model_code).map_err(|e| format!("{e}"))?;

    let view_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<odoo>
    <record id="view_{mod}_tree" model="ir.ui.view">
        <field name="name">{mod}.tree</field>
        <field name="model">{dot}</field>
        <field name="arch" type="xml"><tree><field name="name"/></tree></field>
    </record>
    <record id="view_{mod}_form" model="ir.ui.view">
        <field name="name">{mod}.form</field>
        <field name="model">{dot}</field>
        <field name="arch" type="xml"><form><sheet><group><field name="name"/></group></sheet></form></field>
    </record>
</odoo>
"#, mod = module_name, dot = dot_name
    );
    std::fs::write(base.join("views").join(format!("{module_name}_view.xml")), view_xml).map_err(|e| format!("{e}"))?;

    let csv = format!(
        "id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink\n\
         access_{mod}_user,{mod}.user,model_{dot},base.group_user,1,1,1,1\n",
        mod = module_name, dot = dot_name
    );
    std::fs::write(base.join("security").join("ir.model.access.csv"), csv).map_err(|e| format!("{e}"))?;

    std::fs::write(base.join("tests").join("__init__.py"), "# -*- coding: utf-8 -*-\n").map_err(|e| format!("{e}"))?;

    Ok(base.display().to_string())
}

/// 解析 DTCloud 模块的 manifest。
#[tauri::command]
pub async fn dtcloud_parse_manifest(module_path: String) -> Result<serde_json::Value, String> {
    let manifest_path = Path::new(&module_path).join("__manifest__.py");
    if !manifest_path.exists() {
        return Err("找不到 __manifest__.py".into());
    }
    let content = std::fs::read_to_string(&manifest_path).map_err(|e| format!("读取失败: {e}"))?;

    // 简单解析关键字段（不执行 Python）
    let extract = |key: &str| -> String {
        let pattern = format!("'{key}':");
        if let Some(pos) = content.find(&pattern) {
            let after = &content[pos + pattern.len()..];
            let trimmed = after.trim();
            if trimmed.starts_with('"') || trimmed.starts_with("'") {
                let quote = trimmed.chars().next().unwrap();
                let end = trimmed[1..].find(quote).map(|i| i + 1).unwrap_or(0);
                return trimmed[1..end].to_string();
            }
        }
        String::new()
    };

    Ok(serde_json::json!({
        "name": extract("name"),
        "version": extract("version"),
        "description": extract("description"),
        "author": extract("author"),
        "path": module_path,
    }))
}

/// 删除 DTCloud 模块。
#[tauri::command]
pub async fn dtcloud_delete_module(module_name: String) -> Result<(), String> {
    // 防止路径遍历攻击
    if module_name.contains('/') || module_name.contains('\\') || module_name.contains("..") || module_name.is_empty() {
        return Err("无效的模块名称".to_string());
    }
    let base = dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir().join(&module_name);
    if !base.exists() {
        return Err(format!("模块 '{}' 不存在", module_name));
    }
    std::fs::remove_dir_all(&base).map_err(|e| format!("删除失败: {e}"))?;
    Ok(())
}

/// 列出所有 DTCloud 模块。
#[tauri::command]
pub async fn dtcloud_list_modules() -> Result<Vec<serde_json::Value>, String> {
    let addons_dir = dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir();
    let mut modules = Vec::new();
    
    if !addons_dir.exists() {
        return Ok(modules);
    }
    
    if let Ok(entries) = std::fs::read_dir(&addons_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let manifest_path = path.join("__manifest__.py");
                if manifest_path.exists() {
                    let name = path.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_string();
                    
                    // 简单读取版本和描述
                    let content = std::fs::read_to_string(&manifest_path).unwrap_or_default();
                    let version = extract_manifest_field(&content, "version");
                    let description = extract_manifest_field(&content, "description");
                    
                    modules.push(serde_json::json!({
                        "name": name,
                        "path": path.display().to_string(),
                        "version": version,
                        "description": description,
                    }));
                }
            }
        }
    }
    
    modules.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(modules)
}

fn extract_manifest_field(content: &str, field: &str) -> Option<String> {
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with(&format!("'{field}':")) || line.starts_with(&format!("\"{field}\":")) {
            let value = line.splitn(2, ':').nth(1)?.trim();
            let value = value.trim_matches(|c| c == '\'' || c == '\"' || c == ',');
            return Some(value.to_string());
        }
    }
    None
}
