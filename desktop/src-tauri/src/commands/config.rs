//! 模型配置命令。

use tauri::{AppHandle, Emitter};

/// 获取模型配置（完整版：包含每个 provider 的 models 列表）。
#[tauri::command]
pub async fn get_model_config() -> Result<serde_json::Value, String> {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    let providers: Vec<serde_json::Value> = config
        .providers
        .iter()
        .map(|p| {
            serde_json::json!({
                "name": p.name,
                "kind": p.kind,
                "apiKey": if p.api_key.is_empty() { String::new() } else { "****".to_string() },
                "baseUrl": p.base_url,
                "model": p.model,
                "models": p.models,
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
        if !models.is_empty() {
            let escaped: Vec<String> = models
                .iter()
                .map(|m| format!("\"{}\"", escape_toml_string(m)))
                .collect();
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
                "model": p.model,
                "models": p.models,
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
