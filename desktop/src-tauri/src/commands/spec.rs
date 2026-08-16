//! Spec 生成命令。
//!
//! 直连大模型（不走 agent 框架），把用户的需求描述转成结构化技术规格文档。
//! 采用 SSE 流式输出，每个 delta 通过 `spec-event` 事件回传前端，体验上像
//! 打字机一样逐字浮现，且不会因 max_tokens 上限硬截断。
//!
//! 错误处理：返回稳定的错误码（`SPEC_*`），前端 i18n 映射成当前语言的文案；
//! 携带动态参数时附 `|` 分隔的字段，前端按需取用。这样切英文界面不会看到中文。

use dtcloud_code_core::sse::sse_line_stream;
use futures::StreamExt;
use serde::Deserialize;
use tauri::{AppHandle, Emitter};

const RESPONSE_HEADER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// 需求描述为空。
const ERR_EMPTY: &str = "SPEC_EMPTY_REQUIREMENT";
/// 没有配置任何 provider。
const ERR_NO_PROVIDER: &str = "SPEC_NO_PROVIDER";
/// provider 存在但 API key 既没填也没从环境变量读到。
const ERR_NO_API_KEY: &str = "SPEC_NO_API_KEY";
/// provider 的 kind 不是 OpenAI 兼容协议（本命令只实现了 chat/completions 格式）。
const ERR_UNSUPPORTED_KIND: &str = "SPEC_UNSUPPORTED_KIND";
/// 网络 / 下游错误，附带状态码与正文。
fn err_api(status: reqwest::StatusCode, text: &str) -> String {
    format!("SPEC_API_ERROR|{}|{}", status.as_u16(), text)
}

/// 根据 provider 配置解析出 (provider_name, base_url, model, api_key)，或返回对应错误码。
fn resolve_provider() -> Result<(String, String, String, String), String> {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    if config.providers.is_empty() {
        return Err(ERR_NO_PROVIDER.into());
    }

    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or(ERR_NO_PROVIDER)?;

    // 本命令只拼 OpenAI 兼容的 /chat/completions + Bearer；claude 等 Anthropic
    // 原生协议（/v1/messages + x-api-key）打过去必 401/404，提前明确拒绝，
    // 而不是让用户看到一个莫名其妙的下游报错。
    if provider_entry.kind != "openai" {
        return Err(ERR_UNSUPPORTED_KIND.into());
    }

    let api_key = if !provider_entry.api_key.is_empty() {
        provider_entry.api_key.clone()
    } else if !provider_entry.api_key_env.is_empty() {
        std::env::var(&provider_entry.api_key_env).unwrap_or_default()
    } else {
        String::new()
    };
    if api_key.is_empty() {
        return Err(ERR_NO_API_KEY.into());
    }

    let base_url = provider_entry.base_url.trim_end_matches('/').to_string();
    let model = provider_entry.model.clone();
    Ok((provider_entry.name.clone(), base_url, model, api_key))
}

/// SSE 单行解析：OpenAI 兼容格式 `data: {"choices":[{"delta":{"content":"..."}}]}`。
/// 返回 `Some(text)` 表示有增量；`None` 表示该行无 content（如角色标记、
/// `[DONE]` 结束标记、空行、或解析失败的行）。
#[derive(Deserialize)]
struct StreamChunk {
    choices: Vec<StreamChoice>,
}
#[derive(Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: StreamDelta,
}
#[derive(Deserialize, Default)]
struct StreamDelta {
    #[serde(default)]
    content: Option<String>,
}

fn parse_delta(line: &str) -> Option<String> {
    // sse_line_stream 返回的行仍含 `data:` 前缀（见 core sse.rs 测试）。
    // 非数据行（如注释 `:`、event 行、空行）直接跳过。
    let data = line.strip_prefix("data:")?.trim();
    if data.is_empty() || data == "[DONE]" {
        return None;
    }
    serde_json::from_str::<StreamChunk>(data)
        .ok()
        .and_then(|c| c.choices.into_iter().next())
        .and_then(|ch| ch.delta.content)
        .filter(|s| !s.is_empty())
}

/// 根据需求描述生成结构化技术规格文档（流式）。
///
/// 结果通过 `spec-event` 事件（payload 为纯文本增量）逐段回传；
/// 命令返回即表示生成完成。
#[tauri::command]
pub async fn spec_generate(app: AppHandle, requirement: String) -> Result<(), String> {
    let requirement = requirement.trim();
    if requirement.is_empty() {
        return Err(ERR_EMPTY.into());
    }

    let (provider_name, base_url, model, api_key) = resolve_provider()?;

    let system = "你是一位资深软件架构师与需求分析师。根据用户的需求描述，\
输出一份结构化、可执行的技术规格文档。使用 Markdown，依次包含以下章节：\
概述、功能需求、数据模型、接口设计、非功能需求、里程碑与任务拆解、验收标准。\
要求严谨、具体、可验证、无歧义。";
    let prompt = format!("# 需求描述\n\n{requirement}\n\n请生成完整的技术规格文档。");

    // 流式 + 不设 max_tokens：规格文档可能较长，让模型自然结束，避免硬截断。
    // temperature 0.3 保留：偏严谨、少发挥，适合规格这种需要准确性的输出。
    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": prompt},
        ],
        "temperature": 0.3,
        "stream": true,
    });

    // 总超时 300s：reqwest 默认无超时，下游挂住时前端会永远"生成中"；
    // 规格文档流式生成耗时较长，给足 5 分钟。
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| format!("SPEC_NETWORK|{e}"))?;
    let url = format!("{base_url}/chat/completions");

    let mut attempt: u32 = 0;
    let resp = loop {
        attempt += 1;
        let send = client
            .post(&url)
            .header("Authorization", format!("Bearer {api_key}"))
            .header("Content-Type", "application/json")
            .json(&body)
            .send();

        let resp = match tokio::time::timeout(RESPONSE_HEADER_TIMEOUT, send).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(e)) => {
                if attempt > dtcloud_code_core::provider_retry::MAX_RETRIES {
                    return Err(format!("SPEC_NETWORK|{provider_name}: {e}"));
                }
                tokio::time::sleep(std::time::Duration::from_millis(
                    dtcloud_code_core::provider_retry::retry_backoff_ms(attempt),
                ))
                .await;
                continue;
            }
            Err(_) => {
                if attempt > dtcloud_code_core::provider_retry::MAX_RETRIES {
                    return Err(format!(
                        "SPEC_NETWORK|{provider_name}: timed out waiting for response headers after {}s",
                        RESPONSE_HEADER_TIMEOUT.as_secs()
                    ));
                }
                tokio::time::sleep(std::time::Duration::from_millis(
                    dtcloud_code_core::provider_retry::retry_backoff_ms(attempt),
                ))
                .await;
                continue;
            }
        };

        if resp.status().is_success() {
            break resp;
        }

        let status = resp.status();
        let retry_after_ms =
            dtcloud_code_core::provider_retry::parse_retry_after_ms(resp.headers());
        let text = tokio::time::timeout(std::time::Duration::from_secs(30), resp.text())
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default();

        if !dtcloud_code_core::provider_retry::is_retryable_status(status)
            || attempt > dtcloud_code_core::provider_retry::MAX_RETRIES
        {
            return Err(err_api(status, &text));
        }

        tokio::time::sleep(std::time::Duration::from_millis(
            retry_after_ms
                .unwrap_or_else(|| dtcloud_code_core::provider_retry::retry_backoff_ms(attempt)),
        ))
        .await;
    };

    // 用核心 crate 的 SSE 行解析器：把 reqwest byte stream 转成逐行文本。
    // 每收到一行 `data: {...}` 就解析 delta.content 并 emit 给前端。
    let mut lines = sse_line_stream(resp.bytes_stream());

    while let Some(line_result) = lines.next().await {
        match line_result {
            Ok(line) => {
                if let Some(delta) = parse_delta(&line) {
                    let _ = app.emit("spec-event", delta);
                }
            }
            Err(e) => {
                // 行级解析错误通常是网络抖动/截断，不致命——记录并继续。
                // 真正致命的错误会在 rx 关闭后由 while 自然退出。
                eprintln!("[spec] SSE line error (non-fatal): {e}");
            }
        }
    }

    Ok(())
}
