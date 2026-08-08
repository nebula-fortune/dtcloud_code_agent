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

        Ok(Self {
            name: cfg.name,
            model: cfg.model,
            model_alias,
            base_url,
            api_key,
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
            body["reasoning_effort"] = serde_json::json!(effort.as_str());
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
/// - 文件不存在/读取失败 → 返回 None（该附件被静默跳过，不阻断请求）
#[allow(dead_code)] // 暂未在 production 路径触发（探针/路由只用元信息），保留供后续
fn resolve_image_for_openai(path: &str) -> Option<String> {
    // http(s) URL 直接透传
    if path.starts_with("http://") || path.starts_with("https://") {
        return Some(path.to_string());
    }
    // 本地文件 → base64 data URL
    let p = std::path::Path::new(path);
    if !p.exists() {
        tracing::warn!(path = path, "图片附件文件不存在，跳过");
        return None;
    }
    let bytes = match std::fs::read(p) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(path = path, error = %e, "读取图片附件失败，跳过");
            return None;
        }
    };
    // 扩展名 → mime（默认 png）
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "png".into());
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "image/png", // 未知扩展名保守用 png
    };
    let b64 = base64_encode(&bytes);
    Some(format!("data:{mime};base64,{b64}"))
}

/// 最小 base64 编码（避免引入新依赖；标准字母表，无换行）。
fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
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
            let resp = dtcloud_code_core::provider_retry::send_with_retries(&self.name, || {
                self.client
                    .post(&url)
                    .header("Authorization", format!("Bearer {}", self.api_key))
                    .header("Content-Type", "application/json")
                    .json(&body)
                    .send()
            })
            .await?;

            streaming::stream_sse(resp, cancel, self.name.clone())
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
        };
        let body = p.build_body(&req, true);
        assert_eq!(body["reasoning_effort"], "high");
    }

    #[test]
    fn test_build_body_omits_reasoning_effort_when_none() {
        let p = test_provider();
        let req = Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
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
}
