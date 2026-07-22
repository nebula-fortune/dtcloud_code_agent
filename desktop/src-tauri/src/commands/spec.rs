//! Spec 生成命令。

use tauri::{AppHandle, Emitter};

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
