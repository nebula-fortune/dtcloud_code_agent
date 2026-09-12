//! 代码审查命令。

use tauri::{AppHandle, Emitter};

/// 智能代码审查：获取当前 diff，发送给 AI 审查。
///
/// 事件协议（review-event）：`status` 进度 / `chunk` 结果正文 /
/// `done` 完成 / `error` 失败。所有出口（成功/失败/异常）都有对应事件。
#[tauri::command]
pub async fn code_review(app: AppHandle, paths: Vec<String>) -> Result<(), String> {
    if let Err(e) = run_code_review(&app, &paths).await {
        let _ = app.emit(
            "review-event",
            serde_json::json!({ "event_type": "error", "data": e }),
        );
    }
    Ok(())
}

async fn run_code_review(app: &AppHandle, paths: &[String]) -> Result<(), String> {
    // 本轮审查按文件复用 git_diff，覆盖未暂存、已暂存和未跟踪文件；
    // 手动打开 Review 面板时 paths 为空，仍审查整个工作区。
    let (diff, staged) = if paths.is_empty() {
        load_workspace_diff().await?
    } else {
        let mut scoped = Vec::new();
        for path in paths {
            let file_diff = super::git::git_diff(path.clone()).await?;
            if !file_diff.is_empty() {
                scoped.push(file_diff);
            }
        }
        (scoped.join("\n"), String::new())
    };

    let full_diff = if diff.is_empty() && staged.is_empty() {
        // 没有未提交的 diff，直接返回提示
        let _ = app.emit(
            "review-event",
            serde_json::json!({ "event_type": "chunk", "data": "没有检测到代码变更（git diff 为空）。请先修改代码后再审查。" }),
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
        model_alias: None,
        compat: None,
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

    let _ = app.emit(
        "review-event",
        serde_json::json!({ "event_type": "status", "data": "AI 正在分析代码..." }),
    );

    let resp = super::provider_request::post_openai_request(
        &provider_cfg.name,
        &provider_cfg.base_url,
        &api_key,
        &body,
    )
    .await
    .map_err(|e| format!("审查请求失败: {e}"))?;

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
        serde_json::json!({ "event_type": "chunk", "data": review }),
    );
    let _ = app.emit(
        "review-event",
        serde_json::json!({ "event_type": "done", "data": "" }),
    );

    Ok(())
}

async fn load_workspace_diff() -> Result<(String, String), String> {
    let diff_output = super::git::git_readonly()
        .args(["diff"])
        .output()
        .await
        .map_err(|e| format!("git diff 失败: {e}"))?;
    let staged_output = super::git::git_readonly()
        .args(["diff", "--cached"])
        .output()
        .await
        .map_err(|e| format!("git staged diff 失败: {e}"))?;

    let diff = if diff_output.status.success() {
        String::from_utf8_lossy(&diff_output.stdout).to_string()
    } else {
        String::new()
    };
    let staged = if staged_output.status.success() {
        String::from_utf8_lossy(&staged_output.stdout).to_string()
    } else {
        String::new()
    };
    Ok((diff, staged))
}
