//! OpenAI-compatible provider implementation.

mod streaming;

use std::time::Duration;

use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::provider::{
    strip_model_date_suffix, Chunk, Provider, ProviderConfig, Request,
};
// redact_secrets 已下沉到 provider_error_classify，本文件不再直接调用。
use reqwest::Client;

/// 限制连接建立（握手）阶段的挂起，不限制流式响应的整体时长。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Register the "openai" provider factory.
pub fn register() {
    dtcloud_code_core::provider::register_factory(
        "openai",
        Box::new(|cfg| {
            let provider = OpenAiProvider::from_config(cfg).map_err(CoreError::ProviderError)?;
            Ok(Box::new(provider))
        }),
    );
}

/// OpenAI-compatible provider.
pub struct OpenAiProvider {
    name: String,
    model: String,
    /// User-facing short alias from `[[providers]].model_alias`. Falls back to
    /// `self.model` when unset, so existing configs (and the `Provider`
    /// default trait impl) keep the same behaviour.
    model_alias: String,
    base_url: String,
    api_key: String,
    /// 方言 flag（数据化 compat 表）；None = 标准 OpenAI 行为。
    compat: Option<dtcloud_code_core::provider::ModelCompat>,
    /// 免费网关配额用的本机设备 ID（`extra["device_id"]` 透传；仅内置
    /// 免费通道由 `core::provider::provider_config_from_entry` 注入）。
    device_id: Option<String>,
    /// 设备标识（`extra["device_name"]` 透传；网关管理后台认设备用）。
    device_name: Option<String>,
    client: Client,
}

impl OpenAiProvider {
    pub fn from_config(cfg: ProviderConfig) -> std::result::Result<Self, String> {
        let api_key = dtcloud_code_secrets::get_secret(
            &cfg.api_key,
            &cfg.api_key_env,
            "dtcloud-code",
            &cfg.name,
        )
        .map_err(|e| e.to_string())?;

        let base_url = cfg.base_url.trim_end_matches('/').to_string();

        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .tcp_nodelay(true)
            .build()
            .map_err(|e| e.to_string())?;

        let model_alias = cfg
            .model_alias
            .unwrap_or_else(|| strip_model_date_suffix(&cfg.model).into_owned());

        // compat 表：extra.compat 或顶层 compat 字段（ProviderEntry 已透传）。
        let compat = cfg.compat.or_else(|| {
            Some(dtcloud_code_core::provider::ModelCompat::from_extra(
                &cfg.extra,
            ))
        });

        // 免费网关设备身份（extra 透传；普通 provider 的 extra 不含这两键，
        // 保持 None 不注入头）。
        let device_id = cfg
            .extra
            .get("device_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let device_name = cfg
            .extra
            .get("device_name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        Ok(Self {
            name: cfg.name,
            model: cfg.model,
            model_alias,
            base_url,
            api_key,
            compat,
            device_id,
            device_name,
            client,
        })
    }

    fn chat_url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    /// Build the JSON body for a chat completion request.
    fn build_body(&self, request: &Request, stream: bool) -> serde_json::Value {
        let messages: Vec<serde_json::Value> = request
            .messages
            .iter()
            .map(|m| self.serialize_message(m))
            .collect();

        // Honour per-request model override (used by `/model` runtime switch):
        // empty/None falls back to the provider's configured default model.
        let model = request.model.as_deref().unwrap_or(&self.model);
        let mut body = serde_json::json!({
            "model": model,
            "messages": messages,
            "stream": stream,
        });
        // 单请求生成上限(warming 用 Some(1));None 保持端点默认。
        if let Some(max_tokens) = request.max_tokens {
            body["max_tokens"] = serde_json::json!(max_tokens);
        }

        if !request.tools.is_empty() {
            let tools: Vec<serde_json::Value> = request
                .tools
                .iter()
                .map(|t| {
                    serde_json::json!({
                        "type": "function",
                        "function": {
                            "name": t.name,
                            "description": t.description,
                            "parameters": t.parameters,
                        }
                    })
                })
                .collect();
            body["tools"] = serde_json::json!(tools);
        }

        // Reasoning effort hint (the `/effort` slash command). OpenAI-compatible
        // endpoints (DeepSeek-R1 / OpenAI o-series / Qwen / GLM) accept the
        // `reasoning_effort` field with lowercase low/medium/high values.
        if let Some(effort) = request.reasoning_effort {
            // compat: 部分端点对 reasoning_effort 一律 4xx（omp 坑清单：Codex 系）。
            let dropped = self
                .compat
                .as_ref()
                .is_some_and(|c| c.drop_reasoning_effort);
            if !dropped {
                body["reasoning_effort"] = serde_json::json!(effort.as_str());
            }
        }

        body
    }

    fn serialize_message(&self, msg: &dtcloud_code_core::message::Message) -> serde_json::Value {
        use dtcloud_code_core::message::Role;
        let role_str = |r: &Role| -> &'static str {
            match r {
                Role::System => "system",
                Role::User => "user",
                Role::Assistant => "assistant",
                Role::Tool => "tool",
            }
        };
        match msg.role {
            Role::System | Role::User | Role::Assistant => {
                let mut val = serde_json::json!({
                    "role": role_str(&msg.role),
                    "content": msg.content,
                });
                // ── 阶段 26：多模态附件传输 ──
                // 当 user 消息带 Image 附件时，把 content 从纯字符串升级为
                // OpenAI content_parts 数组（text + image_url），让 vision 模型
                // 真正收到图片。Assistant/System 消息不带附件（按定义）。
                // 图片路径处理：本地文件 → data:image/<ext>;base64,<...>；
                // http(s) URL → 直接传 URL。
                if msg.role == Role::User && !msg.attachments.is_empty() {
                    let mut parts: Vec<serde_json::Value> =
                        vec![serde_json::json!({"type": "text", "text": msg.content})];
                    for att in &msg.attachments {
                        // Audio/File 暂不在 OpenAI content_parts 里传输（各厂商
                        // 格式不一，留给后续；当前只让 vision 落地）。
                        if let dtcloud_code_core::message::Attachment::Image { path, .. } = att {
                            if let Some(image_url) = resolve_image_for_openai(path) {
                                parts.push(serde_json::json!({
                                    "type": "image_url",
                                    "image_url": { "url": image_url }
                                }));
                            }
                        }
                    }
                    if parts.len() > 1 {
                        val["content"] = serde_json::json!(parts);
                    }
                }
                if !msg.tool_calls.is_empty() {
                    let tcs: Vec<serde_json::Value> = msg
                        .tool_calls
                        .iter()
                        .map(|tc| {
                            serde_json::json!({
                                "id": tc.id,
                                "type": "function",
                                "function": {
                                    "name": tc.name,
                                    "arguments": tc.arguments,
                                }
                            })
                        })
                        .collect();
                    val["tool_calls"] = serde_json::json!(tcs);
                }
                val
            }
            Role::Tool => {
                serde_json::json!({
                    "role": "tool",
                    "tool_call_id": msg.tool_call_id,
                    "content": msg.content,
                })
            }
        }
    }
}

/// 阶段 26：把图片路径解析成 OpenAI `image_url.url` 可接受的格式。
///
/// - `http://` / `https://` URL → 直接返回（OpenAI 原生支持 URL）
/// - 本地文件路径 → 读文件 + base64 编码 → `data:image/<ext>;base64,<...>`
///   （mime 推断与读取在 core 的 `read_image_base64`，与 claude provider 共享）
/// - 文件不存在/读取失败 → 返回 None（该附件被静默跳过，不阻断请求）
#[allow(dead_code)] // 暂未在 production 路径触发（探针/路由只用元信息），保留供后续
fn resolve_image_for_openai(path: &str) -> Option<String> {
    // http(s) URL 直接透传
    if path.starts_with("http://") || path.starts_with("https://") {
        return Some(path.to_string());
    }
    // 本地文件 → base64 data URL
    dtcloud_code_core::util::read_image_base64(path)
        .map(|data| format!("data:{};base64,{}", data.mime, data.b64))
}

impl Provider for OpenAiProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn short_alias(&self) -> &str {
        &self.model_alias
    }

    fn stream<'life0, 'async_trait>(
        &'life0 self,
        request: Request,
        cancel: tokio_util::sync::CancellationToken,
    ) -> core::pin::Pin<
        Box<
            dyn core::future::Future<Output = Result<tokio::sync::mpsc::Receiver<Result<Chunk>>>>
                + Send
                + 'async_trait,
        >,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let url = self.chat_url();
            let body = self.build_body(&request, true);

            tracing::debug!(url = %url, "streaming request");

            // 只对"建立请求/拿到响应头"阶段重试：连接级错误、429、5xx。
            // 一旦拿到 2xx Response 交给 stream_sse 后不再重试（无法恢复半截流）。
            // 重试/退避/错误分类逻辑共享自 core::provider_retry。
            let resp =
                dtcloud_code_core::provider_retry::send_with_retries(&self.name, &cancel, || {
                    // 免费网关配额：带本机设备身份（仅内置免费通道的 extra
                    // 会注入这两键，见 provider_config_from_entry）。
                    let mut req = self
                        .client
                        .post(&url)
                        .header("Authorization", format!("Bearer {}", self.api_key))
                        .header("Content-Type", "application/json");
                    if let Some(id) = &self.device_id {
                        req = req.header("x-device-id", id);
                    }
                    if let Some(name) = &self.device_name {
                        req = req.header("x-device-name", name);
                    }
                    req.json(&body).send()
                })
                .await?;

            // compat: 部分端点偶发「finish=stop 且 0 内容」的空补全（omp 坑清单
            // empty-completion-retry）。开启时重试一次——注意此时连接必须重建，
            // 由外层 complete() 的请求循环承担；此处流层只检测并把空结果
            // 上抛为可重试错误信号。
            // 实际策略：收流时若 compat.empty_completion_retry 且全流零产出，
            // 返回 Err（provider_retry 层按 Retryable 分类自动重试）。
            let compat = self.compat.clone().unwrap_or_default();
            let mut rx =
                streaming::stream_sse(resp, cancel.clone(), self.name.clone(), compat.clone())?;
            if !compat.empty_completion_retry {
                return Ok(rx);
            }
            // 检测空流：拉完整个流若无任何 TextDelta/ToolCall/Reasoning 且无 Err，
            // 以 Retryable 错误终止（外层 provider_retry 重发请求）。
            // 为不 double-buffer 大流，采用「旁路窥探」：转发所有 chunk，仅计数。
            let provider_name = self.name.clone();
            let (tx2, rx2) = tokio::sync::mpsc::channel(64);
            tokio::spawn(async move {
                let mut produced = false;
                let mut stream_err = false;
                while let Some(item) = rx.recv().await {
                    match &item {
                        Ok(dtcloud_code_core::provider::Chunk::TextDelta(_))
                        | Ok(dtcloud_code_core::provider::Chunk::ReasoningDelta(_))
                        | Ok(dtcloud_code_core::provider::Chunk::ToolCall(_)) => produced = true,
                        Err(_) => stream_err = true,
                        _ => {}
                    }
                    if tx2.send(item).await.is_err() {
                        return; // consumer dropped
                    }
                }
                if !produced && !stream_err {
                    // 结构化分类：空流归 EmptyStream（可重试、不写能力卡），
                    // 不再塌缩成 ProviderError(String) 让降级链判 Unknown。
                    let err = dtcloud_code_core::error::CoreError::ProviderErrorTyped {
                        kind: dtcloud_code_core::error::ProviderErrorKind::EmptyStream,
                        status: None,
                        message: "empty completion (finish=stop, zero content); retrying"
                            .to_string(),
                        provider: provider_name.clone(),
                        retry_after_secs: None,
                    };
                    let _ = tx2.send(Err(err)).await;
                }
            });
            Ok(rx2)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::message::{Message, ToolCall};
    use std::sync::Arc;

    fn test_provider() -> OpenAiProvider {
        OpenAiProvider {
            name: "test".into(),
            model: "test-model".into(),
            model_alias: "test-model".into(),
            base_url: "https://api.example.com".into(),
            api_key: "sk-test".into(),
            client: Client::new(),
            compat: None,
            device_id: None,
            device_name: None,
        }
    }

    fn provider_config(model: &str, model_alias: Option<&str>) -> ProviderConfig {
        ProviderConfig {
            name: "test".into(),
            kind: "openai".into(),
            base_url: "https://api.example.com".into(),
            model: model.into(),
            api_key: "sk-test".into(),
            api_key_env: String::new(),
            extra: std::collections::HashMap::new(),
            model_alias: model_alias.map(str::to_string),
            compat: None,
        }
    }

    #[test]
    fn from_config_derives_date_stripped_alias_and_respects_explicit_alias() {
        let anthropic =
            OpenAiProvider::from_config(provider_config("claude-3-5-sonnet-20240620", None))
                .unwrap();
        assert_eq!(anthropic.short_alias(), "claude-3-5-sonnet");

        let openai =
            OpenAiProvider::from_config(provider_config("gpt-4o-2024-08-06", None)).unwrap();
        assert_eq!(openai.short_alias(), "gpt-4o");

        let explicit =
            OpenAiProvider::from_config(provider_config("gpt-4o-2024-08-06", Some("short")))
                .unwrap();
        assert_eq!(explicit.short_alias(), "short");
    }

    #[test]
    fn test_chat_url() {
        let p = test_provider();
        assert_eq!(p.chat_url(), "https://api.example.com/chat/completions");
    }

    #[test]
    fn test_chat_url_trailing_slash() {
        // chat_url doesn't re-strip — from_config already removes trailing slashes
        let p = OpenAiProvider {
            base_url: "https://api.example.com/".into(),
            ..test_provider()
        };
        assert_eq!(p.chat_url(), "https://api.example.com//chat/completions");
    }

    #[test]
    fn test_build_body_simple() {
        let p = test_provider();
        let req = Request {
            messages: Arc::new(vec![Message::user("hello")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        };
        let body = p.build_body(&req, true);
        assert_eq!(body["model"], "test-model");
        assert_eq!(body["stream"], true);
        assert!(body.get("tools").is_none());
    }

    #[test]
    fn test_build_body_with_tools() {
        let p = test_provider();
        let req = Request {
            messages: Arc::new(vec![Message::user("hello")]),
            tools: Arc::new(vec![dtcloud_code_core::provider::ToolSchema {
                name: "bash".into(),
                description: "Shell".into(),
                parameters: serde_json::json!({"type": "object"}),
            }]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        };
        let body = p.build_body(&req, true);
        assert!(body.get("tools").is_some());
        assert_eq!(body["tools"][0]["function"]["name"], "bash");
    }

    #[test]
    fn test_build_body_honours_request_model_override() {
        // `/model` runtime switch: Request.model overrides the provider's
        // configured default model in the outgoing JSON body.
        let p = test_provider();
        let req = Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: Some("deepseek-reasoner".into()),
            reasoning_effort: None,
            max_tokens: None,
        };
        let body = p.build_body(&req, true);
        assert_eq!(body["model"], "deepseek-reasoner");
    }

    #[test]
    fn test_build_body_falls_back_to_provider_model_when_no_override() {
        let p = test_provider();
        let req = Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        };
        let body = p.build_body(&req, true);
        assert_eq!(body["model"], "test-model");
    }

    #[test]
    fn test_build_body_reasoning_effort_emitted_when_set() {
        use dtcloud_code_core::provider::ReasoningEffort;
        let p = test_provider();
        let req = Request {
            messages: Arc::new(vec![Message::user("think")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: Some(ReasoningEffort::High),
            max_tokens: None,
        };
        let body = p.build_body(&req, true);
        assert_eq!(body["reasoning_effort"], "high");
    }

    #[test]
    fn test_build_body_max_tokens_only_when_set() {
        let p = test_provider();
        let mut req = Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        };
        let body = p.build_body(&req, true);
        assert!(
            body.get("max_tokens").is_none(),
            "None keeps endpoint default"
        );
        req.max_tokens = Some(1);
        let body = p.build_body(&req, true);
        assert_eq!(body["max_tokens"], 1, "warming override passes through");
    }

    #[test]
    fn test_build_body_omits_reasoning_effort_when_none() {
        let p = test_provider();
        let req = Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        };
        let body = p.build_body(&req, true);
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn test_serialize_user_message() {
        let p = test_provider();
        let msg = Message::user("hi");
        let val = p.serialize_message(&msg);
        assert_eq!(val["role"], "user");
        assert_eq!(val["content"], "hi");
    }

    #[test]
    fn test_serialize_assistant_with_tool_calls() {
        let p = test_provider();
        let msg = Message::assistant_with_tool_calls(
            "thinking",
            vec![ToolCall {
                id: "call_1".into(),
                name: "read_file".into(),
                arguments: r#"{"path":"x"}"#.into(),
            }],
        );
        let val = p.serialize_message(&msg);
        assert_eq!(val["role"], "assistant");
        assert!(val.get("tool_calls").is_some());
    }

    #[test]
    fn test_serialize_tool_message() {
        let p = test_provider();
        let msg = Message::tool_result("call_1", "result", false);
        let val = p.serialize_message(&msg);
        assert_eq!(val["role"], "tool");
        assert_eq!(val["tool_call_id"], "call_1");
    }

    /// Batch 7.3 cache contract: assembling the same session twice must
    /// produce a byte-identical messages prefix; reasoning_effort is a
    /// top-level parameter and must not reorder the prefix.
    #[test]
    fn build_body_messages_prefix_is_stable_across_assembly() {
        let p = test_provider();
        let messages = vec![
            Message::system("sys"),
            Message::user("hello"),
            Message::assistant_with_tool_calls(
                "working",
                vec![ToolCall {
                    id: "c1".into(),
                    name: "grep_tool".into(),
                    arguments: r#"{"q":"x"}"#.into(),
                }],
            ),
            Message::tool_result("c1", "results", false),
        ];
        let mk = |effort: Option<dtcloud_code_core::provider::ReasoningEffort>| Request {
            messages: std::sync::Arc::new(messages.clone()),
            tools: std::sync::Arc::new(vec![]),
            model: None,
            reasoning_effort: effort,
            max_tokens: None,
        };
        let body1 = p.build_body(&mk(None), true);
        let body2 = p.build_body(&mk(None), true);
        assert_eq!(
            body1["messages"], body2["messages"],
            "same session must serialize identically across assemblies"
        );
        let body3 = p.build_body(
            &mk(Some(dtcloud_code_core::provider::ReasoningEffort::Medium)),
            true,
        );
        assert_eq!(
            body3["messages"], body1["messages"],
            "effort switch must not reorder the messages prefix"
        );
        assert_eq!(body3["reasoning_effort"], "medium");
    }

    /// Batch 7.3 cache contract: MCP enable appends, never reorders - the
    /// already-enabled prefix stays byte-identical.
    #[test]
    fn build_body_tools_are_append_only() {
        let p = test_provider();
        let schema = |name: &str| dtcloud_code_core::provider::ToolSchema {
            name: name.into(),
            description: "d".into(),
            parameters: serde_json::json!({"type": "object"}),
        };
        let mk = |tools: Vec<dtcloud_code_core::provider::ToolSchema>| Request {
            messages: std::sync::Arc::new(vec![Message::user("hi")]),
            tools: std::sync::Arc::new(tools),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        };
        let body1 = p.build_body(&mk(vec![schema("t1")]), false);
        let body2 = p.build_body(&mk(vec![schema("t1"), schema("t2")]), false);
        let tools1 = body1["tools"].as_array().unwrap();
        let tools2 = body2["tools"].as_array().unwrap();
        assert_eq!(tools2.len(), tools1.len() + 1, "enable must append");
        assert_eq!(
            tools1[0], tools2[0],
            "existing prefix must stay byte-identical"
        );
        assert_eq!(tools2[1]["function"]["name"], "t2");
    }

    /// Batch 7.3 cache contract: ReasoningDelta only flows to UI events and
    /// never lands in the Message history - serialized history must not carry
    /// any reasoning payload. If Message ever grows a thinking field, this is
    /// the guard.
    #[test]
    fn build_body_history_never_carries_reasoning_payload() {
        let p = test_provider();
        let req = Request {
            messages: std::sync::Arc::new(vec![
                Message::system("sys"),
                Message::assistant("answer"),
                Message::user("next"),
            ]),
            tools: std::sync::Arc::new(vec![]),
            model: None,
            reasoning_effort: Some(dtcloud_code_core::provider::ReasoningEffort::Medium),
            max_tokens: None,
        };
        let body = p.build_body(&req, false);
        let text = body.to_string();
        assert!(
            !text.contains("reasoning_content"),
            "history must not carry reasoning payload"
        );
    }
}
