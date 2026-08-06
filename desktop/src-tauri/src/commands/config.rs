//! 模型配置命令。

use tauri::{AppHandle, Emitter};

/// 返回用户主目录路径（String 形式），供各 commands 模块拼接
/// `.dtcloud-code/...` 子路径。
///
/// 用 core 的 `home_dir()`（$HOME 优先，Windows 回退 %USERPROFILE%），
/// 与 config crate 的 `dtcloud_data_dir()` 路径保持一致。此前多个命令
/// 直接读 `std::env::var("HOME")`，在 Windows 原生环境（无 HOME）下返回
/// 空串，导致路径拼成 `/.dtcloud-code/...`（根目录），记忆/技能/MCP/规则
/// /agent 配置等持久化功能全部失效。集中到此处统一修正。
pub(crate) fn home_str() -> String {
    dtcloud_code_core::util::home_dir()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 获取模型配置（完整版：包含每个 provider 的 models 列表）。
///
/// 返回字段说明：
/// - `apiKey`：已保存的明文 key 会掩码为 "****"；空则空串
/// - `apiKeyEnv`：provider 配置的环境变量名（如 `DEEPSEEK_API_KEY`），供前端提示
/// - `apiKeyResolved`：当 provider 既没存明文 key、但配了 env 时，实际能否从环境读到 key
///   —— 让前端能显示"已从环境变量自动识别"而不必让用户手动粘贴
#[tauri::command]
pub async fn get_model_config() -> Result<serde_json::Value, String> {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    let providers: Vec<serde_json::Value> = config
        .providers
        .iter()
        .map(|p| {
            // 实际能否拿到 key：明文 key 优先，否则看环境变量是否非空
            let has_plain = !p.api_key.is_empty();
            let env_resolved = !p.api_key_env.is_empty()
                && std::env::var(&p.api_key_env).map(|v| !v.is_empty()).unwrap_or(false);
            serde_json::json!({
                "name": p.name,
                "kind": p.kind,
                "apiKey": if has_plain { "****".to_string() } else { String::new() },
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
    Ok(serde_json::json!({
        "defaultModel": config.default_model,
        "activeModel": config.default_model,
        "providers": providers,
    }))
}

/// 将 provider 配置写入 config.toml。
fn write_config_toml(default_model: &str, providers: &[serde_json::Value]) -> Result<(), String> {
    // 用 home_str()（$HOME 优先，Windows 回退 %USERPROFILE%），与
    // load_or_auto() 的读取路径保持一致。见 home_str() 文档。
    let home = home_str();
    if home.is_empty() {
        return Err("无法确定用户主目录（$HOME / %USERPROFILE% 均未设置）".into());
    }
    let config_dir = std::path::PathBuf::from(&home).join(".dtcloud-code");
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
        let before_providers = content
            .split("[[providers]]")
            .next()
            .unwrap_or("")
            .trim_end();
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
                    || trimmed.starts_with("context_window")
                    || trimmed.starts_with("thinking")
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
        // 环境变量名（如 DEEPSEEK_API_KEY）：保留写入，避免下次启动丢配置
        let api_key_env = p["apiKeyEnv"].as_str().unwrap_or("");
        let api_key_env_line = if api_key_env.is_empty() {
            String::new()
        } else {
            format!("api_key_env = \"{}\"", escape_toml_string(api_key_env))
        };
        let models = p["models"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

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
        if !api_key_env_line.is_empty() {
            lines.push(api_key_env_line);
        }
        if !models.is_empty() {
            let escaped: Vec<String> = models
                .iter()
                .map(|m| format!("\"{}\"", escape_toml_string(m)))
                .collect();
            lines.push(format!("models   = [{}]", escaped.join(", ")));
        }
        if let Some(cw) = p["contextWindow"].as_u64() {
            if cw > 0 {
                lines.push(format!("context_window = {cw}"));
            }
        }
        if let Some(thinking) = p["thinking"].as_str() {
            if !thinking.is_empty() {
                lines.push(format!("thinking = \"{}\"", escape_toml_string(thinking)));
            }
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
        .or_else(|| {
            providers
                .first()
                .and_then(|p| p["name"].as_str().map(String::from))
        })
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
    // 同样保留 api_key_env：前端没编辑这个字段（UI 只显示），保存时从磁盘回填，
    // 否则 write 会把它丢掉，下次启动就不识别环境变量了。
    let existing_envs: std::collections::HashMap<String, String> = existing
        .providers
        .iter()
        .map(|p| (p.name.clone(), p.api_key_env.clone()))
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
        // 前端未传 apiKeyEnv 时，从磁盘配置回填
        if p["apiKeyEnv"].as_str().map(|s| s.is_empty()).unwrap_or(true) {
            if let Some(name) = p["name"].as_str() {
                if let Some(env) = existing_envs.get(name) {
                    if !env.is_empty() {
                        p["apiKeyEnv"] = serde_json::Value::from(env.clone());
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
        let found_provider = config
            .providers
            .iter()
            .find(|p| p.name.to_lowercase() == model_name.to_lowercase());
        if let Some(p) = found_provider {
            (p.name.clone(), None)
        } else {
            // 尝试在所有 provider 的 models 中查找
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

    // 如果指定了具体 model，更新 provider 的 model 字段
    if let Some(model_id) = &model_id {
        if let Some(provider) = config
            .providers
            .iter_mut()
            .find(|p| p.name == provider_name)
        {
            provider.model = model_id.clone();
        }
    }

    // 更新 default_model 为 provider 名称
    config.default_model = provider_name.clone();

    // 持久化
    let providers_json: Vec<serde_json::Value> = config
        .providers
        .iter()
        .map(|p| {
            serde_json::json!({
                "name": p.name,
                "kind": p.kind,
                "baseUrl": p.base_url,
                "apiKey": p.api_key,
                "apiKeyEnv": p.api_key_env,
                "model": p.model,
                "models": p.models,
                "contextWindow": p.context_window,
                "thinking": p.thinking,
            })
        })
        .collect();
    write_config_toml(&config.default_model, &providers_json)?;
    let _ = app.emit("model-changed", ());

    let display_model = model_id.unwrap_or_else(|| {
        config
            .providers
            .iter()
            .find(|p| p.name == provider_name)
            .map(|p| p.model.clone())
            .unwrap_or_default()
    });
    Ok(format!("已切换到: {provider_name}/{display_model}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_providers_toml_renders_full_block() {
        // 模拟前端 set_model_config 传来的 provider 结构。
        let providers = vec![serde_json::json!({
            "name": "deepseek",
            "kind": "openai",
            "baseUrl": "https://api.deepseek.com",
            "model": "deepseek-chat",
            "apiKey": "sk-test-123",
            "models": ["deepseek-chat", "deepseek-reasoner"],
        })];
        let out = build_providers_toml(&providers);
        assert!(out.contains("[[providers]]"), "缺 [[providers]] 头");
        assert!(out.contains("name     = \"deepseek\""), "name 行错误");
        assert!(out.contains("base_url = \"https://api.deepseek.com\""));
        assert!(out.contains("api_key  = \"sk-test-123\""), "api_key 未写入");
        assert!(out.contains("\"deepseek-chat\", \"deepseek-reasoner\""), "models 列表错误");
    }

    #[test]
    fn build_providers_toml_skips_masked_key() {
        // 前端回传 "****" 时不应写 api_key（避免把掩码当真 key 落盘）。
        let providers = vec![serde_json::json!({
            "name": "deepseek",
            "kind": "openai",
            "baseUrl": "https://api.deepseek.com",
            "model": "deepseek-chat",
            "apiKey": "****",
        })];
        let out = build_providers_toml(&providers);
        assert!(!out.contains("api_key"), "掩码 key 不应写入: {out}");
    }

    #[test]
    fn write_config_toml_appends_providers_on_first_write() {
        // 首次写入：config.toml 原本不存在 [[providers]]，应追加完整块。
        // 用临时 HOME 隔离，避免污染真实配置。
        let tmp = tempfile::TempDir::new().unwrap();
        // write_config_toml 用 home_str() → home_dir()；设 HOME 指向临时目录。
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
            if let Some(h) = prev_home { std::env::set_var("HOME", h); }
            if let Some(u) = prev_userprofile { std::env::set_var("USERPROFILE", u); }
        }
        assert!(result.is_ok(), "write_config_toml 失败: {:?}", result.err());
        let written = std::fs::read_to_string(tmp.path().join(".dtcloud-code/config.toml")).unwrap();
        assert!(written.contains("default_model = \"deepseek\""), "缺 default_model: {written}");
        assert!(written.contains("[[providers]]"), "缺 providers 块: {written}");
        assert!(written.contains("api_key  = \"sk-real-key\""), "缺 api_key: {written}");
    }
}
