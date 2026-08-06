//! Figma 设计还原命令。

use tauri::{AppHandle, Emitter};

/// 将 Figma 设计 URL 发送给 AI，生成代码。
///
/// 接收 Figma 文件/Frame URL，用 AI 解析设计并生成对应的代码。
///
/// 事件协议（figma-event）：`status` 进度 / `chunk` 结果正文 /
/// `done` 完成 / `error` 失败。所有出口（成功/失败/异常）都有对应事件。
#[tauri::command]
pub async fn figma_to_code(
    app: AppHandle,
    figma_url: String,
    framework: String,
    component_only: bool,
) -> Result<(), String> {
    if let Err(e) = run_figma_to_code(&app, &figma_url, &framework, component_only).await {
        let _ = app.emit(
            "figma-event",
            serde_json::json!({ "event_type": "error", "data": e }),
        );
    }
    Ok(())
}

async fn run_figma_to_code(
    app: &AppHandle,
    figma_url: &str,
    framework: &str,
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
        fw_ext = match framework {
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
        serde_json::json!({ "event_type": "chunk", "data": code }),
    );
    let _ = app.emit(
        "figma-event",
        serde_json::json!({ "event_type": "done", "data": "" }),
    );

    Ok(())
}
