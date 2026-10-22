//! Anthropic Messages API provider (Claude).
//!
//! Implements the `Provider` trait against Anthropic's `/v1/messages` endpoint,
//! which uses a different request/response/streaming schema than OpenAI Chat
//! Completions:
//! - Auth: `x-api-key` + `anthropic-version` headers (not Bearer).
//! - System prompt: top-level `system` field (not a message role).
//! - Tools: `input_schema` (not `parameters`), no `function` wrapper.
//! - Streaming: typed events (`message_start`, `content_block_delta`, ...).
//! - Tool calls: `tool_use` content blocks; results go back as `tool_result`
//!   blocks inside a `user` turn (not a `tool` role).

use std::time::Duration;

use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::message::{Message, Role};
use dtcloud_code_core::provider::{
    strip_model_date_suffix, Chunk, Provider, ProviderConfig, Request,
};
// redact_secrets 已下沉到 provider_error_classify，本文件不再直接调用。
use reqwest::Client;

/// 限制连接建立（握手）阶段的挂起，不限制流式响应的整体时长。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub mod streaming;

/// Register the "claude" provider factory.
pub fn register() {
    dtcloud_code_core::provider::register_factory(
        "claude",
        Box::new(|cfg| {
            let provider = ClaudeProvider::from_config(cfg).map_err(CoreError::ProviderError)?;
            Ok(Box::new(provider))
        }),
    );
}

/// Anthropic Messages API provider.
pub struct ClaudeProvider {
    name: String,
    model: String,
    /// User-facing short alias from `[[providers]].model_alias`. Falls back to
    /// `self.model` when unset, so existing configs (and the `Provider`
    /// default trait impl) keep the same behaviour.
    model_alias: String,
    base_url: String,
    api_key: String,
    /// `max_tokens` is required by Anthropic. Default 8192.
    max_tokens: u32,
    /// 是否注入 prompt-cache 断点(默认 true)。个别 Claude 兼容代理对
    /// `cache_control` 字段报错时的逃生门:`[providers.xxx.extra]
    /// disable_cache_control = true`。
    cache_control: bool,
    client: Client,
}

impl ClaudeProvider {
    /// Build a provider from resolved config.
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

        let max_tokens = cfg
            .extra
            .get("max_tokens")
            .and_then(|v| v.as_u64())
            .map(|v| v as u32)
            .unwrap_or(8192);

        let model_alias = cfg
            .model_alias
            .unwrap_or_else(|| strip_model_date_suffix(&cfg.model).into_owned());

        let cache_control = cfg
            .extra
            .get("disable_cache_control")
            .and_then(|v| v.as_bool())
            .map(|v| !v)
            .unwrap_or(true);

        Ok(Self {
            name: cfg.name,
            model: cfg.model,
            model_alias,
            base_url,
            api_key,
            max_tokens,
            cache_control,
            client,
        })
    }

    fn messages_url(&self) -> String {
        format!("{}/messages", self.base_url.trim_end_matches('/'))
    }

    /// Build the Anthropic Messages API request body.
    ///
    /// System messages are hoisted to the top-level `system` field; consecutive
    /// tool-result messages are merged into a single `user` turn with multiple
    /// `tool_result` blocks (Anthropic requires strict user/assistant
    /// alternation and has no `tool` role).
    fn build_body(&self, request: &Request) -> serde_json::Value {
        let model = request.model.as_deref().unwrap_or(&self.model);

        let mut system_parts: Vec<String> = Vec::new();
        let mut turns: Vec<Turn> = Vec::new();
        for msg in request.messages.iter() {
            if msg.role == Role::System {
                system_parts.push(msg.content.clone());
            } else {
                push_turn(&mut turns, msg);
            }
        }

        let messages: Vec<serde_json::Value> = turns.iter().map(Turn::to_json).collect();

        let mut body = serde_json::json!({
            "model": model,
            // 单请求覆盖(warming 用 Some(1) 压生成成本);默认回配置值。
            "max_tokens": request.max_tokens.unwrap_or(self.max_tokens),
            "messages": messages,
            "stream": true,
        });
        if !system_parts.is_empty() {
            body["system"] = serde_json::json!(system_parts.join("\n\n"));
        }
        // Reasoning effort hint (the `/effort` slash command). Anthropic uses
        // `thinking.budget_tokens` instead of OpenAI's `reasoning_effort`. The
        // budget must be < max_tokens, so clamp it in case a user lowered
        // `max_tokens` below the default mapping (e.g. 2048 + High=6000 would
        // otherwise trigger an HTTP 400).
        if let Some(effort) = request.reasoning_effort {
            let budget_tokens = effort
                .anthropic_budget()
                .min(self.max_tokens.saturating_sub(1));
            body["thinking"] = serde_json::json!({
                "type": "enabled",
                "budget_tokens": budget_tokens,
            });
        }
        if !request.tools.is_empty() {
            let tools: Vec<serde_json::Value> = request
                .tools
                .iter()
                .map(|t| {
                    serde_json::json!({
                        "name": t.name,
                        "description": t.description,
                        "input_schema": t.parameters,
                    })
                })
                .collect();
            body["tools"] = serde_json::json!(tools);
        }
        if self.cache_control {
            apply_cache_breakpoints(&mut body);
        }
        body
    }
}

/// Prompt-cache 断点注入(对标 pi/omp 的 cache_control 策略;Anthropic
/// 上限 4 个,此处用 3 个):
/// 断点 1 是 system 块(system 会话内稳定,钉住最大稳定前缀);断点 2 是
/// 最后一个 tool(tools 只增不减——MCP 按需披露——且顺序稳定,工具段
/// 增长时旧前缀仍可复用);断点 3 是最后一条消息的最后一个 content
/// block(滚动断点,增量对话复用)。
/// 写入溢价 1.25×(5min TTL),读命中 0.1×;断点低于最小可缓存长度时
/// Anthropic 静默不建缓存,无害。system 从字符串升级为 blocks 数组是
/// API 明确支持的形式(cache_control 只能挂在 block 上)。
fn apply_cache_breakpoints(body: &mut serde_json::Value) {
    let marker = || serde_json::json!({"type": "ephemeral"});
    // 1) system
    if let Some(system) = body.get("system") {
        if let Some(text) = system.as_str() {
            body["system"] = serde_json::json!([{
                "type": "text",
                "text": text,
                "cache_control": marker(),
            }]);
        }
    }
    // 2) 最后一个 tool
    if let Some(tools) = body.get_mut("tools").and_then(|t| t.as_array_mut()) {
        if let Some(last) = tools.last_mut() {
            last["cache_control"] = marker();
        }
    }
    // 3) 最后一条消息的最后一个 content block。content 为字符串时升级为
    //    blocks 数组(单 text block + 标记),与正常多 block 路径一致。
    if let Some(messages) = body.get_mut("messages").and_then(|m| m.as_array_mut()) {
        if let Some(last_msg) = messages.last_mut() {
            match last_msg.get_mut("content") {
                Some(serde_json::Value::String(text)) => {
                    let text = text.clone();
                    last_msg["content"] = serde_json::json!([{
                        "type": "text",
                        "text": text,
                        "cache_control": marker(),
                    }]);
                }
                Some(serde_json::Value::Array(blocks)) => {
                    if let Some(last_block) = blocks.last_mut() {
                        last_block["cache_control"] = marker();
                    }
                }
                _ => {}
            }
        }
    }
}

/// A single Anthropic message turn.
enum Turn {
    /// 阶段 26：User 消息携带 attachments，让 vision 图片能传输成
    /// Anthropic image content block。无附件时 attachments 为空。
    User {
        text: String,
        attachments: Vec<dtcloud_code_core::message::Attachment>,
    },
    Assistant {
        text: String,
        tool_uses: Vec<ToolUse>,
    },
    ToolResults(Vec<ToolResultBlock>),
}

struct ToolUse {
    id: String,
    name: String,
    input: serde_json::Value,
}

struct ToolResultBlock {
    tool_use_id: String,
    content: String,
    is_error: bool,
}

fn push_turn(turns: &mut Vec<Turn>, msg: &Message) {
    match msg.role {
        Role::User => turns.push(Turn::User {
            text: msg.content.clone(),
            attachments: msg.attachments.clone(),
        }),
        Role::Assistant => {
            let tool_uses: Vec<ToolUse> = msg
                .tool_calls
                .iter()
                .map(|tc| ToolUse {
                    id: tc.id.clone(),
                    name: tc.name.clone(),
                    input: serde_json::from_str(&tc.arguments).unwrap_or(serde_json::json!({})),
                })
                .collect();
            turns.push(Turn::Assistant {
                text: msg.content.clone(),
                tool_uses,
            });
        }
        Role::Tool => {
            let block = ToolResultBlock {
                tool_use_id: msg.tool_call_id.clone().unwrap_or_default(),
                content: msg.content.clone(),
                is_error: msg.is_error.unwrap_or(false),
            };
            match turns.last_mut() {
                Some(Turn::ToolResults(blocks)) => blocks.push(block),
                _ => turns.push(Turn::ToolResults(vec![block])),
            }
        }
        Role::System => {}
    }
}

impl Turn {
    fn to_json(&self) -> serde_json::Value {
        match self {
            Turn::User { text, attachments } => {
                // 阶段 26：无附件 → 纯文本（保持旧行为）；有图片附件 →
                // content_parts 数组（text + image），让 vision 模型收到图片。
                if attachments.is_empty() {
                    serde_json::json!({"role": "user", "content": text})
                } else {
                    let mut parts: Vec<serde_json::Value> =
                        vec![serde_json::json!({"type": "text", "text": text})];
                    for att in attachments {
                        if let dtcloud_code_core::message::Attachment::Image { path, .. } = att {
                            if let Some((media_type, data)) = resolve_image_for_claude(path) {
                                parts.push(serde_json::json!({
                                    "type": "image",
                                    "source": {
                                        "type": "base64",
                                        "media_type": media_type,
                                        "data": data,
                                    }
                                }));
                            }
                        }
                    }
                    serde_json::json!({"role": "user", "content": parts})
                }
            }
            Turn::Assistant { text, tool_uses } => {
                let mut content: Vec<serde_json::Value> = Vec::new();
                if !text.is_empty() {
                    content.push(serde_json::json!({"type": "text", "text": text}));
                }
                for tu in tool_uses {
                    content.push(serde_json::json!({
                        "type": "tool_use",
                        "id": tu.id,
                        "name": tu.name,
                        "input": tu.input,
                    }));
                }
                serde_json::json!({"role": "assistant", "content": content})
            }
            Turn::ToolResults(blocks) => {
                let content: Vec<serde_json::Value> = blocks
                    .iter()
                    .map(|b| {
                        let mut v = serde_json::json!({
                            "type": "tool_result",
                            "tool_use_id": b.tool_use_id,
                            "content": b.content,
                        });
                        if b.is_error {
                            v["is_error"] = serde_json::json!(true);
                        }
                        v
                    })
                    .collect();
                serde_json::json!({"role": "user", "content": content})
            }
        }
    }
}

/// 阶段 26：把图片路径解析成 Anthropic image block 需要的 (media_type, base64_data)。
///
/// Anthropic 不接受图片 URL（只接受 base64 source）。URL → None（静默跳过，
/// 见下方权衡注释）；本地文件的 mime 推断与读取在 core 的 `read_image_base64`
/// （与 openai provider 共享）。文件不存在/读取失败 → None（静默跳过）。
fn resolve_image_for_claude(path: &str) -> Option<(String, String)> {
    if path.starts_with("http://") || path.starts_with("https://") {
        // Anthropic 不支持 URL——必须下载转 base64。但本 crate 的 reqwest
        // 没开 blocking feature，异步下载又需要 runtime 句柄（build_body 是
        // 同步函数）。权衡：URL 图片场景罕见（Claude 附件几乎都是本地路径），
        // 这里跳过 URL，只支持本地文件。需要 URL 下载的用户可先下载到本地。
        tracing::warn!(
            url = path,
            "Claude provider 暂不支持 URL 图片（需先下载到本地）；已跳过"
        );
        return None;
    }
    dtcloud_code_core::util::read_image_base64(path).map(|data| (data.mime, data.b64))
}

impl Provider for ClaudeProvider {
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
            let url = self.messages_url();
            let body = self.build_body(&request);

            tracing::debug!(url = %url, "claude streaming request");

            // 只对"建立请求/拿到响应头"阶段重试：连接级错误、429、5xx。
            // 一旦拿到 2xx Response 交给 stream_sse 后不再重试（无法恢复半截流）。
            // 重试/退避/错误分类逻辑共享自 core::provider_retry。
            let resp =
                dtcloud_code_core::provider_retry::send_with_retries(&self.name, &cancel, || {
                    self.client
                        .post(&url)
                        .header("x-api-key", &self.api_key)
                        .header("anthropic-version", "2023-06-01")
                        .header("content-type", "application/json")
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
    use dtcloud_code_core::provider::ToolSchema;
    use std::sync::Arc;

    fn test_provider() -> ClaudeProvider {
        ClaudeProvider {
            name: "test".into(),
            model: "claude-sonnet-4-test".into(),
            model_alias: "claude-sonnet-4-test".into(),
            base_url: "https://api.anthropic.com/v1".into(),
            api_key: "sk-ant-test".into(),
            max_tokens: 8192,
            cache_control: true,
            client: Client::new(),
        }
    }

    fn provider_config(model: &str, model_alias: Option<&str>) -> ProviderConfig {
        ProviderConfig {
            name: "test".into(),
            kind: "claude".into(),
            base_url: "https://api.anthropic.com/v1".into(),
            model: model.into(),
            api_key: "sk-ant-test".into(),
            api_key_env: String::new(),
            extra: std::collections::HashMap::new(),
            model_alias: model_alias.map(str::to_string),
            compat: None,
        }
    }

    #[test]
    fn from_config_derives_date_stripped_alias_and_respects_explicit_alias() {
        let anthropic =
            ClaudeProvider::from_config(provider_config("claude-3-5-sonnet-20240620", None))
                .unwrap();
        assert_eq!(anthropic.short_alias(), "claude-3-5-sonnet");

        let openai =
            ClaudeProvider::from_config(provider_config("gpt-4o-2024-08-06", None)).unwrap();
        assert_eq!(openai.short_alias(), "gpt-4o");

        let explicit =
            ClaudeProvider::from_config(provider_config("gpt-4o-2024-08-06", Some("short")))
                .unwrap();
        assert_eq!(explicit.short_alias(), "short");
    }

    #[test]
    fn messages_url_appends_messages() {
        let p = test_provider();
        assert_eq!(p.messages_url(), "https://api.anthropic.com/v1/messages");
    }

    #[test]
    fn messages_url_strips_trailing_slash() {
        let mut p = test_provider();
        p.base_url = "https://api.anthropic.com/v1/".into();
        assert_eq!(p.messages_url(), "https://api.anthropic.com/v1/messages");
    }

    #[test]
    fn build_body_system_hoisted_to_toplevel() {
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: Arc::new(vec![
                Message::system("you are helpful"),
                Message::user("hi"),
            ]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        });
        // cache 断点默认开启:system 升级为带 cache_control 的 block 数组。
        let system = body["system"].as_array().unwrap();
        assert_eq!(system[0]["text"], "you are helpful");
        assert_eq!(system[0]["cache_control"]["type"], "ephemeral");
        // System must not appear as a message.
        let msgs = body["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["role"], "user");
    }

    #[test]
    fn build_body_merges_consecutive_tool_results() {
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: Arc::new(vec![
                Message::user("list files"),
                Message::assistant_with_tool_calls(
                    "",
                    vec![
                        ToolCall {
                            id: "t1".into(),
                            name: "ls".into(),
                            arguments: "{}".into(),
                        },
                        ToolCall {
                            id: "t2".into(),
                            name: "ls".into(),
                            arguments: "{}".into(),
                        },
                    ],
                ),
                Message::tool_result("t1", "a.txt", false),
                Message::tool_result("t2", "b.txt", false),
            ]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        });
        let msgs = body["messages"].as_array().unwrap();
        // user, assistant, user(tool_results) — 3 turns, not 4.
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[2]["role"], "user");
        let blocks = msgs[2]["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["tool_use_id"], "t1");
        assert_eq!(blocks[1]["tool_use_id"], "t2");
    }

    #[test]
    fn build_body_assistant_tool_use_serializes_parsed_input() {
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: Arc::new(vec![
                Message::user("read foo"),
                Message::assistant_with_tool_calls(
                    "let me read it".to_string(),
                    vec![ToolCall {
                        id: "t1".into(),
                        name: "read_file".into(),
                        arguments: r#"{"path":"foo.rs"}"#.into(),
                    }],
                ),
            ]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        });
        let msgs = body["messages"].as_array().unwrap();
        let content = msgs[1]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2); // text + tool_use
        assert_eq!(content[0]["type"], "text");
        assert_eq!(content[1]["type"], "tool_use");
        assert_eq!(content[1]["input"]["path"], "foo.rs");
    }

    #[test]
    fn build_body_tools_use_input_schema() {
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![ToolSchema {
                name: "ls".into(),
                description: "list dir".into(),
                parameters: serde_json::json!({"type": "object"}),
            }]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        });
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools[0]["name"], "ls");
        assert_eq!(tools[0]["input_schema"]["type"], "object");
        // Must NOT use OpenAI's `function` wrapper or `parameters`.
        assert!(tools[0].get("function").is_none());
        assert!(tools[0].get("parameters").is_none());
    }

    #[test]
    fn build_body_honours_request_model_override() {
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: Some("claude-3-5-haiku-test".into()),
            reasoning_effort: None,
            max_tokens: None,
        });
        assert_eq!(body["model"], "claude-3-5-haiku-test");
    }

    #[test]
    fn build_body_falls_back_to_provider_model() {
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        });
        assert_eq!(body["model"], "claude-sonnet-4-test");
    }

    #[test]
    fn build_body_marks_error_tool_results() {
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: Arc::new(vec![
                Message::assistant_with_tool_calls(
                    "",
                    vec![ToolCall {
                        id: "t1".into(),
                        name: "bash".into(),
                        arguments: "{}".into(),
                    }],
                ),
                Message::tool_result("t1", "boom", true),
            ]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        });
        let msgs = body["messages"].as_array().unwrap();
        let block = &msgs[1]["content"][0];
        assert_eq!(block["is_error"], true);
    }

    #[test]
    fn build_body_max_tokens_from_extra() {
        let mut p = test_provider();
        let mut cfg = ProviderConfig {
            name: "x".into(),
            kind: "claude".into(),
            base_url: "https://api.anthropic.com/v1".into(),
            model: "m".into(),
            api_key: "k".into(),
            api_key_env: String::new(),
            extra: std::collections::HashMap::new(),
            model_alias: None,
            compat: None,
        };
        cfg.extra
            .insert("max_tokens".into(), serde_json::json!(4096));
        p.max_tokens = ClaudeProvider::from_config(cfg).unwrap().max_tokens;
        assert_eq!(p.max_tokens, 4096);

        let body = p.build_body(&Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        });
        assert_eq!(body["max_tokens"], 4096);
    }

    #[test]
    fn build_body_joins_multiple_system_messages() {
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: Arc::new(vec![
                Message::system("rule one"),
                Message::system("rule two"),
                Message::user("hi"),
            ]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        });
        let system = body["system"].as_array().unwrap();
        assert_eq!(
            system[0]["text"],
            "rule one

rule two"
        );
    }

    #[test]
    fn build_body_emits_thinking_block_when_effort_set() {
        use dtcloud_code_core::provider::ReasoningEffort;
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: Arc::new(vec![Message::user("think hard")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: Some(ReasoningEffort::High),
            max_tokens: None,
        });
        assert_eq!(body["thinking"]["type"], "enabled");
        assert_eq!(body["thinking"]["budget_tokens"], 6000);
        // budget must stay under max_tokens (8192 default)
        assert!(
            body["thinking"]["budget_tokens"].as_u64().unwrap()
                < body["max_tokens"].as_u64().unwrap(),
            "budget_tokens must be < max_tokens"
        );
    }

    #[test]
    fn build_body_omits_thinking_when_effort_none() {
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        });
        assert!(body.get("thinking").is_none());
    }

    /// 断点三连:system 升级为带标记的 block、最后一个 tool 挂标记、
    /// 最后一条消息(字符串 content)升级为 blocks 数组并标记尾块。
    #[test]
    fn cache_breakpoints_mark_system_tools_and_last_message() {
        let mut body = serde_json::json!({
            "model": "m",
            "system": "you are an agent",
            "messages": [
                {"role": "user", "content": "hello"},
                {"role": "assistant", "content": [
                    {"type": "text", "text": "hi"},
                    {"type": "tool_use", "id": "t1", "name": "bash", "input": {}}
                ]}
            ],
            "tools": [
                {"name": "bash", "input_schema": {}},
                {"name": "read", "input_schema": {}}
            ]
        });
        apply_cache_breakpoints(&mut body);

        let system = body["system"].as_array().unwrap();
        assert_eq!(system.len(), 1);
        assert_eq!(system[0]["cache_control"]["type"], "ephemeral");
        assert_eq!(system[0]["text"], "you are an agent");

        let tools = body["tools"].as_array().unwrap();
        assert!(
            tools[0].get("cache_control").is_none(),
            "only the last tool carries the marker"
        );
        assert_eq!(tools[1]["cache_control"]["type"], "ephemeral");

        let messages = body["messages"].as_array().unwrap();
        // 字符串 content 的首条消息不标记;末条多 block 消息只标尾块。
        assert!(messages[0]["content"].is_string());
        let last_blocks = messages[1]["content"].as_array().unwrap();
        assert!(last_blocks[0].get("cache_control").is_none());
        assert_eq!(last_blocks[1]["cache_control"]["type"], "ephemeral");
    }

    /// 末条消息为纯文本(字符串 content)时升级为单 text block 数组并标记。
    #[test]
    fn cache_breakpoint_upgrades_string_content_of_last_message() {
        let mut body = serde_json::json!({
            "messages": [
                {"role": "assistant", "content": [{"type": "text", "text": "old"}]},
                {"role": "user", "content": "latest question"}
            ]
        });
        apply_cache_breakpoints(&mut body);
        let messages = body["messages"].as_array().unwrap();
        let blocks = messages[1]["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[0]["text"], "latest question");
        assert_eq!(blocks[0]["cache_control"]["type"], "ephemeral");
    }

    /// build_body 全链路:默认注入断点;extra.disable_cache_control = true
    /// 时完全不注入(兼容代理逃生门)。
    /// Request.max_tokens 覆盖优先于 provider 配置值(warming 用 Some(1)
    /// 压生成成本)。
    #[test]
    fn build_body_honors_per_request_max_tokens() {
        let mut request = Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        };
        request.max_tokens = Some(1);
        let body = test_provider().build_body(&request);
        assert_eq!(body["max_tokens"], 1);
        request.max_tokens = None;
        let body_default = test_provider().build_body(&request);
        assert_eq!(body_default["max_tokens"], 8192);
    }

    #[test]
    fn build_body_respects_cache_control_flag() {
        let request = Request {
            messages: Arc::new(vec![Message::system("sys"), Message::user("hi")]),
            tools: Arc::new(vec![ToolSchema {
                name: "bash".into(),
                description: "run".into(),
                parameters: serde_json::json!({}),
            }]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        };

        let provider = test_provider();
        let body = provider.build_body(&request);
        assert_eq!(
            body["system"].as_array().unwrap()[0]["cache_control"]["type"],
            "ephemeral"
        );
        assert_eq!(
            body["tools"].as_array().unwrap()[0]["cache_control"]["type"],
            "ephemeral"
        );

        // 末条消息(此处是唯一的 user 消息)content 升级为带标记的 block。
        let blocks = body["messages"].as_array().unwrap()[0]["content"]
            .as_array()
            .unwrap();
        assert_eq!(blocks[0]["cache_control"]["type"], "ephemeral");

        let mut disabled = test_provider();
        disabled.cache_control = false;
        let body = disabled.build_body(&request);
        assert!(body["system"].is_string(), "system stays a plain string");
        assert!(body["tools"].as_array().unwrap()[0]
            .get("cache_control")
            .is_none());
        let messages = body["messages"].as_array().unwrap();
        assert!(
            messages[0]["content"].is_string(),
            "message content stays a plain string"
        );
    }

    /// Batch 7.3 cache contract: assembling the same session twice must
    /// produce a byte-identical messages prefix; effort switch must not
    /// reorder it (top-level thinking parameter only).
    #[test]
    fn build_body_messages_prefix_is_stable_across_assembly() {
        let p = test_provider();
        let messages = vec![
            Message::system("sys"),
            Message::user("hi"),
            Message::assistant("working"),
            Message::tool_result("c1", "out", false),
        ];
        let mk = |effort: Option<dtcloud_code_core::provider::ReasoningEffort>| Request {
            messages: std::sync::Arc::new(messages.clone()),
            tools: std::sync::Arc::new(vec![]),
            model: None,
            reasoning_effort: effort,
            max_tokens: None,
        };
        let body1 = p.build_body(&mk(None));
        let body2 = p.build_body(&mk(None));
        assert_eq!(
            body1["messages"], body2["messages"],
            "same session must serialize identically across assemblies"
        );
        let body3 = p.build_body(&mk(Some(
            dtcloud_code_core::provider::ReasoningEffort::High,
        )));
        assert_eq!(
            body3["messages"], body1["messages"],
            "effort switch must not reorder the messages prefix"
        );
    }

    /// Batch 7.3 cache contract: history never carries a thinking payload.
    /// The top-level thinking parameter (effort) is allowed; the messages
    /// array is not.
    #[test]
    fn build_body_history_never_carries_thinking_payload() {
        let p = test_provider();
        let body = p.build_body(&Request {
            messages: std::sync::Arc::new(vec![
                Message::system("sys"),
                Message::assistant("done"),
                Message::user("go"),
            ]),
            tools: std::sync::Arc::new(vec![]),
            model: None,
            reasoning_effort: Some(dtcloud_code_core::provider::ReasoningEffort::High),
            max_tokens: None,
        });
        for msg in body["messages"].as_array().unwrap() {
            assert!(
                msg.get("thinking").is_none(),
                "history must not carry thinking payload"
            );
        }
        assert!(
            body.get("thinking").is_some(),
            "effort injects the top-level thinking param"
        );
    }
}
