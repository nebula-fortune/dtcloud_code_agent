//! 代码补全命令（CUE）。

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
        model_alias: None,
        compat: None,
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

    let model = provider_cfg.model.clone();

    // 构建补全 prompt
    let file_name = file_path.split('/').next_back().unwrap_or("unknown");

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

    let resp = super::provider_request::post_openai_request(
        &provider_cfg.name,
        &provider_cfg.base_url,
        &api_key,
        &body,
    )
    .await
    .map_err(|e| format!("补全请求失败: {e}"))?;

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
