//! 模型配置命令。

use tauri::{AppHandle, Emitter, Manager};

/// 返回用户主目录路径（String 形式），供各 commands 模块拼接
/// `.dtcloud-code/...` 子路径。
///
/// 用 config crate 的 `loader::home_dir()`（评审 C3：与 `load_or_auto()`
/// 的读取路径**同一解析器**——$HOME 优先但过滤 MSYS 风格 `/c/Users/x`，
/// 原生路径语义下它指向当前盘根的 `c\Users\x`；Windows 回退
/// %USERPROFILE%，再回退 HOMEDRIVE+HOMEPATH）。此前走 core 的
/// `util::home_dir()`（HOME 原样采用、无过滤）：MSYS 风格 HOME 下本
/// 函数与 loader 各解析到不同路径，连接模式/模型配置等全部写路径
/// 静默失效。更早版本直接读 `std::env::var("HOME")`，Windows 原生
/// 环境（无 HOME）返回空串导致路径拼成根目录——集中到此处统一
/// 修正的初衷不变。
pub(crate) fn home_str() -> String {
    dtcloud_code_config::loader::home_dir()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 获取模型配置（完整版：包含每个 provider 的 models 列表）。
///
/// 返回字段说明：
/// - `apiKey`：已保存的明文 key 掩码为「首4位 + **** + 尾4位」（如 `sk-ab****wxyz`），
///   ≤8 字符的短 key 整体掩码为 "****"；空则空串。明文永不出后端
/// - `apiKeyEnv`：provider 配置的环境变量名（如 `DEEPSEEK_API_KEY`），供前端提示
/// - `apiKeyResolved`：当 provider 既没存明文 key、但配了 env 时，实际能否从环境读到 key
///   —— 让前端能显示"已从环境变量自动识别"而不必让用户手动粘贴
///
/// 掩码值含 "****" 标记（API key 字符集不含 `*`），前端/保存链路以此识别"未改动"。
fn mask_api_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() > 8 {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{head}****{tail}")
    } else {
        "****".to_string()
    }
}

#[tauri::command]
pub async fn get_model_config() -> Result<serde_json::Value, String> {
    // DT-AI-Free 档位探测（best-effort，与 serve/daemon 同一 budget 语义）：
    // 模型面板打开即刷新清单，desktop 与 webui/daemon 三端一致。缓存 24h 内
    // 直接命中零网络；首开探测 ~2s（8 候选并发），网关不可达静默回落静态
    // 清单——面板是用户主动操作，短暂等待可接受。
    let mut probed = dtcloud_code_config::loader::load_or_auto(None);
    if let Some(entry) = probed
        .providers
        .iter_mut()
        .find(|p| dtcloud_code_config::is_builtin_free(p))
    {
        let budget =
            std::time::Duration::from_secs(dtcloud_code_core::gateway_probe::REFRESH_BUDGET_SECS);
        let refresh = dtcloud_code_core::gateway_probe::refresh_entry_models(entry);
        if tokio::time::timeout(budget, refresh).await.is_err() {
            // 超时保留静态清单，不阻塞面板。
        }
    }
    tokio::task::spawn_blocking(move || {
        let config = probed;
        let providers: Vec<serde_json::Value> = config
            .providers
            .iter()
            .map(|p| {
                let has_plain = !p.api_key.is_empty();
                let env_resolved = !p.api_key_env.is_empty()
                    && std::env::var(&p.api_key_env)
                        .map(|v| !v.is_empty())
                        .unwrap_or(false);
                serde_json::json!({
                    "name": p.name,
                    "kind": p.kind,
                    "apiKey": if has_plain { mask_api_key(&p.api_key) } else { String::new() },
                    "apiKeyEnv": p.api_key_env,
                    "apiKeyResolved": has_plain || env_resolved,
                    "baseUrl": p.base_url,
                    "model": p.model,
                    "models": p.models,
                    "contextWindow": p.context_window,
                    "thinking": p.thinking,
                })
            })
            .collect();
        Ok::<_, String>(serde_json::json!({
            "defaultModel": config.default_model,
            "activeModel": config.default_model,
            "providers": providers,
        }))
    })
    .await
    .map_err(|e| format!("读取模型配置失败: {e}"))?
}

/// 将 provider 配置写入 config.toml。
///
/// 用 toml_edit 结构化读写：解析现有 TOML → 更新对应键 → 序列化写回。
/// 保留用户文件里的注释和未知字段（[tools]/[permissions] 等其他段落），
/// 替代旧的字符串拼接/行首前缀匹配（会误匹配注释、误吞其他段落的行）。
/// 全量写回用户层配置（保留 tools/permissions 等全部字段）。
/// 基底必须来自 `load_user_layer`——禁止直接落盘 `load_or_auto` 的内存态
/// （env 探测条目带明文 key、注入条目违反"绝不落盘"约定）。
fn write_full_user_config(config: &dtcloud_code_config::Config) -> Result<(), String> {
    let home = home_str();
    if home.is_empty() {
        return Err("无法确定用户主目录（$HOME / %USERPROFILE% 均未设置）".into());
    }
    let config_dir = std::path::PathBuf::from(&home).join(".dtcloud-code");
    std::fs::create_dir_all(&config_dir).map_err(|e| format!("创建目录失败: {e}"))?;
    let config_path = config_dir.join("config.toml");
    let content = toml::to_string_pretty(config).map_err(|e| format!("序列化配置失败: {e}"))?;
    std::fs::write(&config_path, content).map_err(|e| format!("写入配置失败: {e}"))?;
    Ok(())
}

fn write_config_toml(default_model: &str, providers: &[serde_json::Value]) -> Result<(), String> {
    // home_str() 与 load_or_auto() 同源（loader::home_dir，含 MSYS 防护），
    // 见 home_str() 文档。
    let home = home_str();
    if home.is_empty() {
        return Err("无法确定用户主目录（$HOME / %USERPROFILE% 均未设置）".into());
    }
    let config_dir = std::path::PathBuf::from(&home).join(".dtcloud-code");
    std::fs::create_dir_all(&config_dir).map_err(|e| format!("创建目录失败: {e}"))?;
    let config_path = config_dir.join("config.toml");

    // 读取现有配置（保留 tools/permissions 等其他字段）
    let existing = if config_path.exists() {
        std::fs::read_to_string(&config_path).unwrap_or_default()
    } else {
        String::new()
    };

    let content = render_config_toml(&existing, default_model, providers)?;
    std::fs::write(&config_path, content).map_err(|e| format!("写入配置失败: {e}"))?;
    Ok(())
}

/// 在现有 TOML 文本上更新 `default_model` 与 `[[providers]]`，返回完整新文本。
/// toml_edit 往返保留注释、格式与未知字段；现有文件损坏时返回错误，
/// 不再像旧的字符串拼接那样静默改坏配置。
fn render_config_toml(
    existing: &str,
    default_model: &str,
    providers: &[serde_json::Value],
) -> Result<String, String> {
    let mut doc = existing
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("解析现有配置失败: {e}"))?;

    doc["default_model"] = toml_edit::value(default_model);
    doc["providers"] = build_providers_item(providers);

    Ok(doc.to_string())
}

/// 由前端传来的 provider JSON 列表构建 TOML `[[providers]]` 数组。
/// 跳过空 / 掩码（含 "****" 标记）的 api_key，避免把掩码当真 key 落盘。
fn build_providers_item(providers: &[serde_json::Value]) -> toml_edit::Item {
    let mut aot = toml_edit::ArrayOfTables::new();
    for p in providers {
        let mut t = toml_edit::Table::new();
        t["name"] = toml_edit::value(p["name"].as_str().unwrap_or(""));
        t["kind"] = toml_edit::value(p["kind"].as_str().unwrap_or("openai"));
        t["base_url"] = toml_edit::value(p["baseUrl"].as_str().unwrap_or(""));

        let model = p["model"].as_str().unwrap_or("");
        if !model.is_empty() {
            t["model"] = toml_edit::value(model);
        }
        let api_key = p["apiKey"].as_str().unwrap_or("");
        if !api_key.is_empty() && !api_key.contains("****") {
            t["api_key"] = toml_edit::value(api_key);
        }
        // 环境变量名（如 DEEPSEEK_API_KEY）：保留写入，避免下次启动丢配置
        let api_key_env = p["apiKeyEnv"].as_str().unwrap_or("");
        if !api_key_env.is_empty() {
            t["api_key_env"] = toml_edit::value(api_key_env);
        }
        let models = p["models"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !models.is_empty() {
            let mut arr = toml_edit::Array::new();
            for m in models {
                arr.push(m.as_str());
            }
            t["models"] = toml_edit::value(arr);
        }
        if let Some(cw) = p["contextWindow"].as_u64() {
            if cw > 0 {
                t["context_window"] = toml_edit::value(cw as i64);
            }
        }
        if let Some(thinking) = p["thinking"].as_str() {
            if !thinking.is_empty() {
                t["thinking"] = toml_edit::value(thinking);
            }
        }
        aot.push(t);
    }
    toml_edit::Item::ArrayOfTables(aot)
}

/// 保存模型配置（支持多个 provider）。
#[tauri::command]
pub async fn set_model_config(app: AppHandle, config: serde_json::Value) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let mut providers = config["providers"].as_array().cloned().unwrap_or_default();
        let default_model = config["defaultModel"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                providers
                    .first()
                    .and_then(|p| p["name"].as_str().map(String::from))
            })
            .unwrap_or_default();

        let existing = dtcloud_code_config::loader::load_or_auto(None);
        let existing_keys: std::collections::HashMap<String, String> = existing
            .providers
            .iter()
            .map(|p| (p.name.clone(), p.api_key.clone()))
            .collect();
        let existing_envs: std::collections::HashMap<String, String> = existing
            .providers
            .iter()
            .map(|p| (p.name.clone(), p.api_key_env.clone()))
            .collect();
        for p in providers.iter_mut() {
            let masked = p["apiKey"]
                .as_str()
                .map(|s| s.is_empty() || s.contains("****"))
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
            if p["apiKeyEnv"]
                .as_str()
                .map(|s| s.is_empty())
                .unwrap_or(true)
            {
                if let Some(name) = p["name"].as_str() {
                    if let Some(env) = existing_envs.get(name) {
                        if !env.is_empty() {
                            p["apiKeyEnv"] = serde_json::Value::from(env.clone());
                        }
                    }
                }
            }
        }

        // 内置免费通道由运行时动态注入（绝不落盘），列表保存时剔除；
        // 下次加载注入照常生效，设置面板仍能看到。
        providers.retain(|p| {
            p["name"].as_str() != Some(dtcloud_code_config::BUILTIN_FREE_PROVIDER_NAME)
        });

        write_config_toml(&default_model, &providers)
    })
    .await
    .map_err(|e| format!("保存模型配置失败: {e}"))??;

    // 不再把 API key 写入进程环境变量：集成终端 spawn 的 shell 会继承进程
    // 环境，子进程可直接读到 key。agent 构建路径（build_agent_components 等）
    // 每次都从 config.toml 重新加载并把 api_key 直接传入 ProviderConfig，
    // 无需环境变量兜底；`api_key_env` 引用用户自有环境变量的机制不受影响。
    let _ = app.emit("model-changed", ());
    Ok(())
}

/// 切换当前使用的模型（持久化到 config.toml）。
#[tauri::command]
pub async fn switch_model(app: AppHandle, model_name: String) -> Result<String, String> {
    let message = tokio::task::spawn_blocking(move || {
        let mut config = dtcloud_code_config::loader::load_or_auto(None);

        let (provider_name, model_id) = if let Some((p, m)) = model_name.split_once('/') {
            (p.to_string(), Some(m.to_string()))
        } else {
            let found_provider = config
                .providers
                .iter()
                .find(|p| p.name.to_lowercase() == model_name.to_lowercase());
            if let Some(p) = found_provider {
                (p.name.clone(), None)
            } else {
                let mut found = None;
                for p in &config.providers {
                    if p.models
                        .iter()
                        .any(|m| m.to_lowercase() == model_name.to_lowercase())
                    {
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
                        let available: Vec<String> = config
                            .providers
                            .iter()
                            .flat_map(|p| {
                                let mut names = vec![p.name.clone()];
                                if !p.model.is_empty() {
                                    names.push(p.model.clone());
                                }
                                names.extend(p.models.iter().cloned());
                                names
                            })
                            .collect();
                        return Err(format!(
                            "未找到模型 '{model_name}'. 可用: {}",
                            available.join(", ")
                        ));
                    }
                }
            }
        };

        if let Some(model_id) = &model_id {
            if let Some(provider) = config
                .providers
                .iter_mut()
                .find(|p| p.name == provider_name)
            {
                provider.model = model_id.clone();
            }
        }

        // fail-fast：目标 provider 构造失败（如选了无 key 的预置模板）则
        // 不落盘、不重建，直接把原因返回给前端。
        let target_entry = config
            .providers
            .iter()
            .find(|p| p.name == provider_name)
            .ok_or_else(|| format!("未找到 provider '{provider_name}'"))?;
        let probe_cfg = dtcloud_code_core::provider::provider_config_from_entry(target_entry);
        if let Err(e) = dtcloud_code_core::provider::new_provider(probe_cfg) {
            return Err(format!("目标 provider 不可用: {e}"));
        }

        // ── 写回走用户文件层（load → modify → save）──
        // 以 load_user_layer 为基底：env 探测条目（携带明文 key）与内置
        // 免费通道注入条目都不会被引入落盘。此前直接序列化内存完整列表，
        // 把明文 key 和注入通道一起写进了 config.toml。
        let mut persist = dtcloud_code_config::load_user_layer();
        if let Some(model_id) = &model_id {
            if let Some(provider) = persist
                .providers
                .iter_mut()
                .find(|p| p.name == provider_name)
            {
                provider.model = model_id.clone();
            }
        }
        persist.default_model = provider_name.clone();
        // 目标是内置免费通道且用户层尚未固化：写入净化形态（extra 清空，
        // 设备身份由装配时动态注入）。下次加载同名条目存在，注入自动跳过。
        // 注：切换目标是 env 探测来源（不在用户层）时只写 default_model——
        // 下次启动 env 探测会重建同名条目；模型级选择（model_id）不持久化。
        if provider_name == dtcloud_code_config::BUILTIN_FREE_PROVIDER_NAME
            && !persist.providers.iter().any(|p| p.name == provider_name)
        {
            persist
                .providers
                .push(dtcloud_code_config::free_channel_persisted_entry(None));
        }
        write_full_user_config(&persist)?;

        let display_model = model_id.unwrap_or_else(|| {
            config
                .providers
                .iter()
                .find(|p| p.name == provider_name)
                .map(|p| p.model.clone())
                .unwrap_or_default()
        });
        Ok::<_, String>(format!("已切换到: {provider_name}/{display_model}"))
    })
    .await
    .map_err(|e| format!("切换模型失败: {e}"))??;
    // 重建进程内 provider/registry：当前会话下一条消息即走新模型。此前
    // 只写盘+发事件，AppState 里缓存的 provider 永不重建——显示切了、
    // 实际对话仍走旧模型。重建失败（理论上已在 fail-fast 拦截）回滚提示。
    let state = app.state::<crate::commands::AppState>();
    if let Err(e) = super::agent_components::rebuild_agent_components(&state).await {
        return Err(format!(
            "配置已保存但 provider 重建失败，重启应用后生效: {e}"
        ));
    }
    let _ = app.emit("model-changed", ());
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 两个改 HOME/USERPROFILE 的测试互斥：env 是进程级全局，并行线程
    /// 互踩会让断言偶发失败。
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn home_str_ignores_msys_style_home_on_windows() {
        // 评审 C3：home_str 必须与 loader::home_dir 同源——MSYS 风格 HOME
        // 在原生路径语义下指向当前盘根的 c\Users\x，写路径若采用会导致
        // 配置写进 loader 永远不读的位置（过滤逻辑本身 cfg(windows)）。
        #[cfg(windows)]
        {
            let _guard = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
            let tmp = tempfile::TempDir::new().unwrap();
            let prev_home = std::env::var_os("HOME");
            let prev_userprofile = std::env::var_os("USERPROFILE");
            // SAFETY: 测试隔离，保存恢复（与既有测试同一模式）。
            unsafe {
                std::env::set_var("HOME", "/c/Users/someone");
                std::env::set_var("USERPROFILE", tmp.path());
            }
            let resolved = home_str();
            unsafe {
                if let Some(h) = prev_home {
                    std::env::set_var("HOME", h);
                }
                if let Some(u) = prev_userprofile {
                    std::env::set_var("USERPROFILE", u);
                }
            }
            assert_eq!(
                std::path::PathBuf::from(&resolved),
                tmp.path(),
                "MSYS 风格 HOME 必须被忽略，回落 USERPROFILE"
            );
        }
    }

    #[test]
    fn build_providers_item_renders_full_block() {
        // 模拟前端 set_model_config 传来的 provider 结构。
        let providers = vec![serde_json::json!({
            "name": "deepseek",
            "kind": "openai",
            "baseUrl": "https://api.deepseek.com",
            "model": "deepseek-chat",
            "apiKey": "sk-test-123",
            "models": ["deepseek-chat", "deepseek-reasoner"],
        })];
        let out = render_config_toml("", "deepseek", &providers).unwrap();
        assert!(out.contains("[[providers]]"), "缺 [[providers]] 头: {out}");
        assert!(out.contains("name = \"deepseek\""), "name 行错误: {out}");
        assert!(out.contains("base_url = \"https://api.deepseek.com\""));
        assert!(
            out.contains("api_key = \"sk-test-123\""),
            "api_key 未写入: {out}"
        );
        assert!(
            out.contains("\"deepseek-chat\", \"deepseek-reasoner\""),
            "models 列表错误: {out}"
        );
    }

    #[test]
    fn mask_api_key_shows_head_and_tail() {
        assert_eq!(mask_api_key("sk-abcdef1234567890"), "sk-a****7890");
        // ≤8 字符的短 key 泄露首末即暴露过半，整体掩码
        assert_eq!(mask_api_key("12345678"), "****");
        assert_eq!(mask_api_key("short"), "****");
    }

    #[test]
    fn build_providers_item_skips_masked_key() {
        // 前端回传掩码值（"****" 或 "sk-a****7890" 首末形式）时不应写 api_key
        // （避免把掩码当真 key 落盘）。
        for masked in ["****", "sk-a****7890"] {
            let providers = vec![serde_json::json!({
                "name": "deepseek",
                "kind": "openai",
                "baseUrl": "https://api.deepseek.com",
                "model": "deepseek-chat",
                "apiKey": masked,
            })];
            let out = render_config_toml("", "deepseek", &providers).unwrap();
            assert!(!out.contains("api_key"), "掩码 key 不应写入: {out}");
        }
    }

    #[test]
    fn render_config_toml_preserves_comments_and_other_sections() {
        // 含注释、注释掉的 default_model、以及 [tools]/[permissions] 段落的配置，
        // 写入后注释与无关段落必须保留，目标键被正确更新（旧实现会误匹配注释、
        // 误吞其他段落的行）。
        let existing = r#"# 顶部用户注释
default_model = "old"

[[providers]]
name = "old"
kind = "openai"
base_url = "https://old.example.com"

# tools 段注释（下方注释行含 default_model 字样，旧实现会误改）
[tools]
# default_model = "commented-out"
shell = true

[permissions]
allow_all = false
"#;
        let providers = vec![serde_json::json!({
            "name": "deepseek",
            "kind": "openai",
            "baseUrl": "https://api.deepseek.com",
            "model": "deepseek-chat",
            "apiKey": "sk-new-key",
            "apiKeyEnv": "DEEPSEEK_API_KEY",
            "models": ["deepseek-chat"],
            "contextWindow": 64000,
            "thinking": "low",
        })];
        let out = render_config_toml(existing, "deepseek", &providers).unwrap();

        // 注释与无关段落保留
        assert!(out.contains("# 顶部用户注释"), "顶部注释丢失: {out}");
        assert!(out.contains("# tools 段注释"), "tools 注释丢失: {out}");
        assert!(
            out.contains("# default_model = \"commented-out\""),
            "注释行被误改: {out}"
        );
        assert!(out.contains("[tools]"), "tools 段丢失: {out}");
        assert!(out.contains("shell = true"), "tools 段内容丢失: {out}");
        assert!(out.contains("[permissions]"), "permissions 段丢失: {out}");
        // 旧 provider 被整体替换
        assert!(
            !out.contains("old.example.com"),
            "旧 provider 未替换: {out}"
        );

        // 结构化解析回读：键值落在正确位置（行为兼容 load_or_auto 的读取路径）
        let doc = out.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(doc["default_model"].as_str(), Some("deepseek"));
        assert_eq!(doc["tools"]["shell"].as_bool(), Some(true));
        assert_eq!(doc["permissions"]["allow_all"].as_bool(), Some(false));
        let arr = doc["providers"]
            .as_array_of_tables()
            .expect("providers 应为表数组");
        assert_eq!(arr.len(), 1);
        let p = arr.get(0).unwrap();
        assert_eq!(p["name"].as_str(), Some("deepseek"));
        assert_eq!(p["api_key"].as_str(), Some("sk-new-key"));
        assert_eq!(p["api_key_env"].as_str(), Some("DEEPSEEK_API_KEY"));
        assert_eq!(p["context_window"].as_integer(), Some(64000));
        assert_eq!(p["thinking"].as_str(), Some("low"));
    }

    #[test]
    fn render_config_toml_rejects_broken_toml() {
        // 现有文件损坏时返回错误，而不是静默改坏配置。
        let err = render_config_toml("default_model = [unclosed", "x", &[]).unwrap_err();
        assert!(err.contains("解析现有配置失败"), "错误信息不符: {err}");
    }

    #[test]
    fn write_config_toml_appends_providers_on_first_write() {
        // 首次写入：config.toml 原本不存在 [[providers]]，应追加完整块。
        // 用临时 HOME 隔离，避免污染真实配置。
        let _guard = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let tmp = tempfile::TempDir::new().unwrap();
        // write_config_toml 用 home_str() → loader::home_dir()；设 HOME 指向临时目录。
        // SAFETY: 测试隔离，保存恢复。
        let prev_home = std::env::var_os("HOME");
        let prev_userprofile = std::env::var_os("USERPROFILE");
        unsafe {
            std::env::set_var("HOME", tmp.path());
            std::env::remove_var("USERPROFILE");
        }
        let providers = vec![serde_json::json!({
            "name": "deepseek",
            "kind": "openai",
            "baseUrl": "https://api.deepseek.com",
            "model": "deepseek-chat",
            "apiKey": "sk-real-key",
        })];
        let result = write_config_toml("deepseek", &providers);
        // 恢复环境变量
        unsafe {
            if let Some(h) = prev_home {
                std::env::set_var("HOME", h);
            }
            if let Some(u) = prev_userprofile {
                std::env::set_var("USERPROFILE", u);
            }
        }
        assert!(result.is_ok(), "write_config_toml 失败: {:?}", result.err());
        let written =
            std::fs::read_to_string(tmp.path().join(".dtcloud-code/config.toml")).unwrap();
        assert!(
            written.contains("default_model = \"deepseek\""),
            "缺 default_model: {written}"
        );
        assert!(
            written.contains("[[providers]]"),
            "缺 providers 块: {written}"
        );
        assert!(
            written.contains("api_key = \"sk-real-key\""),
            "缺 api_key: {written}"
        );
    }
}
